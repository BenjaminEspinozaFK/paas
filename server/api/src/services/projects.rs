//! Proyectos: cada uno es un namespace aislado de Kubernetes.

use serde::Deserialize;

use crate::cluster::namespaces;

use crate::domain::{
    OrgAccess, Project, ProjectUsage, QuotaOverride, Role, UsageItem, User, validate,
};
use crate::error::{AppError, AppResult};
use crate::repositories::projects;
use crate::services::{expiration, orgs};
use crate::state::AppState;

/// Carga un proyecto verificando permisos sobre su organización.
pub async fn access(
    state: &AppState,
    user: &User,
    org_slug: &str,
    project_slug: &str,
    min: Role,
) -> AppResult<(OrgAccess, Project)> {
    let org = orgs::access(state, user, org_slug, min).await?;
    let project = projects::find(&state.db, org.id, project_slug)
        .await?
        .ok_or(AppError::NotFound("project"))?;
    Ok((org, project))
}

pub async fn list(state: &AppState, user: &User, org_slug: &str) -> AppResult<Vec<Project>> {
    let org = orgs::access(state, user, org_slug, Role::Viewer).await?;
    Ok(projects::list(&state.db, org.id).await?)
}

pub async fn get(
    state: &AppState,
    user: &User,
    org_slug: &str,
    project_slug: &str,
) -> AppResult<Project> {
    Ok(access(state, user, org_slug, project_slug, Role::Viewer)
        .await?
        .1)
}

#[derive(Deserialize)]
pub struct CreateProject {
    pub slug: String,
    pub name: String,
}

/// Crea el proyecto y su namespace.
///
/// Primero la fila (dentro de una transacción) y luego el namespace: si
/// Kubernetes falla, la transacción se revierte y no queda nada a medias.
pub async fn create(
    state: &AppState,
    user: &User,
    org_slug: &str,
    input: CreateProject,
) -> AppResult<Project> {
    let org = orgs::access(state, user, org_slug, Role::Admin).await?;
    if expiration::is_past(None, org.expires_at) {
        return Err(AppError::Expired);
    }
    validate::slug("slug", &input.slug, 30)?;
    validate::display_name("name", &input.name)?;
    let namespace = namespaces::build(&org.slug, &input.slug);
    let ns_name = namespaces::name_for(&org.slug, &input.slug);

    let mut tx = state.db.begin().await?;
    let project = projects::insert(&mut *tx, org.id, &input.slug, input.name.trim(), &ns_name)
        .await
        .map_err(|e| AppError::from(e).conflict_as("project slug already taken"))?;
    if let Err(e) = namespaces::create(&state.kube, &namespace).await {
        // Un proyecto recién borrado con el mismo nombre: su namespace sigue
        // terminando de borrarse. Es cuestión de esperar, no un conflicto real.
        if namespaces::is_terminating(&state.kube, &ns_name)
            .await
            .unwrap_or(false)
        {
            return Err(AppError::StillDeleting);
        }
        return Err(AppError::from(e).conflict_as(&format!(
            "namespace {ns_name} already exists in the cluster"
        )));
    }
    // Desde aquí el namespace ya existe: si algo falla, se borra, para que el
    // nombre del proyecto no quede ocupado para siempre por un namespace huérfano.
    let quota = project
        .quota_override
        .effective(&state.config.default_quota);
    let finished = async {
        // Cuota y límites desde el primer momento.
        namespaces::apply_policies(&state.kube, &ns_name, &quota).await?;
        tx.commit().await?;
        Ok::<_, AppError>(())
    }
    .await;
    if let Err(e) = finished {
        if let Err(cleanup) = namespaces::delete(&state.kube, &ns_name).await {
            tracing::warn!(namespace = %ns_name, error = %cleanup, "no se pudo borrar el namespace de un proyecto fallido");
        }
        return Err(e);
    }
    Ok(project)
}

/// Uso de recursos del proyecto frente a su cuota.
pub async fn usage(
    state: &AppState,
    user: &User,
    org_slug: &str,
    project_slug: &str,
) -> AppResult<ProjectUsage> {
    let (_, project) = access(state, user, org_slug, project_slug, Role::Viewer).await?;
    let quota = project
        .quota_override
        .effective(&state.config.default_quota);
    let status = namespaces::quota_status(&state.kube, &project.namespace)
        .await?
        .unwrap_or_default();
    // El límite sale de la cuota guardada (la fuente de verdad): el `status.hard`
    // de Kubernetes se actualiza un momento después de cambiarla.
    let item = |key: &str, hard: String| UsageItem {
        used: status
            .used
            .as_ref()
            .and_then(|m| m.get(key))
            .map_or_else(|| "0".to_string(), |q| q.0.clone()),
        hard,
    };
    Ok(ProjectUsage {
        cpu: item("limits.cpu", quota.cpu),
        memory: item("limits.memory", quota.memory),
        storage: item("requests.storage", quota.storage),
        pods: item("pods", quota.pods.to_string()),
        custom: project.quota_override != QuotaOverride::default(),
    })
}

/// Cambia la cuota de un proyecto. Solo un administrador de la plataforma:
/// las organizaciones no pueden subirse su propia cuota. `None` en un campo
/// vuelve al valor por defecto.
pub async fn set_quota(
    state: &AppState,
    user: &User,
    org_slug: &str,
    project_slug: &str,
    input: QuotaOverride,
) -> AppResult<ProjectUsage> {
    if !user.is_admin {
        return Err(AppError::Forbidden);
    }
    let (_, project) = access(state, user, org_slug, project_slug, Role::Owner).await?;
    validate::quota(&input)?;
    projects::set_quota(&state.db, project.id, &input).await?;
    let quota = input.effective(&state.config.default_quota);
    namespaces::apply_policies(&state.kube, &project.namespace, &quota).await?;
    usage(state, user, org_slug, project_slug).await
}

/// Aplica cuota y límites a todos los proyectos (al arrancar): así los
/// proyectos creados antes de existir las cuotas también las reciben.
pub async fn apply_all_policies(state: &AppState) -> AppResult<usize> {
    let mut applied = 0;
    for project in projects::list_all(&state.db).await? {
        let quota = project
            .quota_override
            .effective(&state.config.default_quota);
        match namespaces::apply_policies(&state.kube, &project.namespace, &quota).await {
            Ok(()) => applied += 1,
            Err(e) => {
                tracing::warn!(namespace = %project.namespace, error = %e, "no se pudo aplicar la cuota")
            }
        }
    }
    Ok(applied)
}

/// Borra el proyecto y su namespace (con todas sus Apps).
pub async fn delete(
    state: &AppState,
    user: &User,
    org_slug: &str,
    project_slug: &str,
) -> AppResult<()> {
    let (_, project) = access(state, user, org_slug, project_slug, Role::Admin).await?;
    if !namespaces::delete(&state.kube, &project.namespace).await? {
        return Err(AppError::Conflict(format!(
            "namespace {} was not created by the platform; refusing to delete it",
            project.namespace
        )));
    }
    Ok(projects::delete(&state.db, project.id).await?)
}
