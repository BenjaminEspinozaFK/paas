//! Proyectos: cada uno es un namespace aislado de Kubernetes.

use serde::Deserialize;

use crate::cluster::namespaces;
use crate::domain::{OrgAccess, Project, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::repositories::projects;
use crate::services::orgs;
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
    validate::slug("slug", &input.slug, 30)?;
    validate::display_name("name", &input.name)?;
    let namespace = namespaces::build(&org.slug, &input.slug);
    let ns_name = namespaces::name_for(&org.slug, &input.slug);

    let mut tx = state.db.begin().await?;
    let project = projects::insert(&mut *tx, org.id, &input.slug, input.name.trim(), &ns_name)
        .await
        .map_err(|e| AppError::from(e).conflict_as("project slug already taken"))?;
    namespaces::create(&state.kube, &namespace)
        .await
        .map_err(|e| {
            AppError::from(e).conflict_as(&format!(
                "namespace {ns_name} already exists in the cluster"
            ))
        })?;
    tx.commit().await?;
    Ok(project)
}

/// Borra el proyecto y su namespace (con todas sus Apps).
pub async fn delete(
    state: &AppState,
    user: &User,
    org_slug: &str,
    project_slug: &str,
) -> AppResult<()> {
    let (_, project) = access(state, user, org_slug, project_slug, Role::Admin).await?;
    namespaces::delete(&state.kube, &project.namespace).await?;
    Ok(projects::delete(&state.db, project.id).await?)
}
