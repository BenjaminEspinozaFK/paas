//! Apps de un proyecto: alta, cambios, baja y streams en vivo.

use futures::StreamExt;
use futures::stream::BoxStream;
use kube::ResourceExt;
use paas_core::{App, AppSpec, EnvVar};
use serde::{Deserialize, Serialize};

use crate::cluster;
use crate::domain::{AppEvent, AppView, LogEvent, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::services::projects;
use crate::state::AppState;

/// Proyecto al que apunta la ruta, con el permiso mínimo ya verificado.
struct Target {
    namespace: String,
    role: Role,
}

async fn target(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    min: Role,
) -> AppResult<Target> {
    let (org, project) = projects::access(state, user, org, project, min).await?;
    Ok(Target {
        namespace: project.namespace,
        role: org.role,
    })
}

/// Valida el nombre de app que llega en la URL. Un nombre inválido no puede
/// existir, así que es 404 (y evita inyectar texto en selectores de Kubernetes).
fn app_name(name: &str) -> AppResult<()> {
    validate::slug("name", name, 40).map_err(|_| AppError::NotFound("app"))
}

/// Vista de la App según el rol: los lectores no ven los valores de las
/// variables de entorno (suelen contener contraseñas y tokens).
fn view(app: &App, role: Role) -> AppView {
    let mut view = AppView::from(app);
    if role < Role::Developer {
        view.mask_env();
    }
    view
}

pub async fn list(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
) -> AppResult<Vec<AppView>> {
    let t = target(state, user, org, project, Role::Viewer).await?;
    let mut apps: Vec<AppView> = cluster::apps::list(&state.kube, &t.namespace)
        .await?
        .iter()
        .map(|app| view(app, t.role))
        .collect();
    apps.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(apps)
}

pub async fn get(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<AppView> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Viewer).await?;
    let app = cluster::apps::get(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))?;
    Ok(view(&app, t.role))
}

#[derive(Deserialize)]
pub struct CreateApp {
    pub name: String,
    pub image: String,
    #[serde(default = "default_port")]
    pub port: i32,
    #[serde(default = "default_replicas")]
    pub replicas: i32,
    #[serde(default)]
    pub env: Vec<EnvVar>,
}

fn default_port() -> i32 {
    8080
}

fn default_replicas() -> i32 {
    1
}

/// Prefijo del dominio que el operator genera: `<app>-<namespace>`.
fn host_prefix(app: &str, namespace: &str) -> String {
    format!("{app}-{namespace}")
}

/// Evita que dos Apps de proyectos distintos terminen con el mismo dominio.
///
/// Como los nombres llevan guiones, combinaciones distintas pueden coincidir:
/// la app `web-acme` del proyecto `shop` y la app `web` del proyecto `acme-shop`
/// generarían el mismo host, y una le "robaría" el tráfico a la otra.
async fn ensure_host_available(state: &AppState, name: &str, namespace: &str) -> AppResult<()> {
    let wanted = host_prefix(name, namespace);
    let taken = cluster::apps::list_all(&state.kube)
        .await?
        .iter()
        .any(|app| {
            let other_ns = app.namespace().unwrap_or_default();
            other_ns != namespace && host_prefix(&app.name_any(), &other_ns) == wanted
        });
    if taken {
        return Err(AppError::Conflict(format!(
            "the address {wanted} is already used by another project; choose another app name"
        )));
    }
    Ok(())
}

pub async fn create(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    input: CreateApp,
) -> AppResult<AppView> {
    let t = target(state, user, org, project, Role::Developer).await?;
    validate::slug("name", &input.name, 40)?;
    validate::app_spec(&input.image, input.port, input.replicas, &input.env)?;
    ensure_host_available(state, &input.name, &t.namespace).await?;

    let app = App::new(
        &input.name,
        AppSpec {
            image: input.image.trim().to_string(),
            port: input.port,
            replicas: input.replicas,
            env: input.env,
            // El dominio lo genera siempre el operator: un usuario no puede
            // elegir uno arbitrario (por ejemplo, el de otra organización).
            host: None,
            restarted_at: None,
        },
    );
    let created = cluster::apps::create(&state.kube, &t.namespace, &app)
        .await
        .map_err(|e| AppError::from(e).conflict_as("an app with that name already exists"))?;
    Ok(view(&created, t.role))
}

/// Cambios parciales: solo se modifican los campos enviados.
#[derive(Deserialize, Serialize)]
pub struct UpdateApp {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replicas: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<Vec<EnvVar>>,
}

pub async fn update(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
    input: UpdateApp,
) -> AppResult<AppView> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Developer).await?;
    let current = cluster::apps::get(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))?;
    // Validamos el resultado final: lo enviado combinado con lo actual.
    validate::app_spec(
        input.image.as_deref().unwrap_or(&current.spec.image),
        input.port.unwrap_or(current.spec.port),
        input.replicas.unwrap_or(current.spec.replicas),
        input.env.as_deref().unwrap_or(&current.spec.env),
    )?;

    let patch = serde_json::to_value(&input).map_err(anyhow::Error::from)?;
    let patched = cluster::apps::patch_spec(&state.kube, &t.namespace, name, patch).await?;
    Ok(view(&patched, t.role))
}

pub async fn delete(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<()> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Developer).await?;
    cluster::apps::delete(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))
}

/// Cambios en vivo de las Apps del proyecto.
pub async fn watch(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
) -> AppResult<BoxStream<'static, AppEvent>> {
    let t = target(state, user, org, project, Role::Viewer).await?;
    let masked = t.role < Role::Developer;
    Ok(cluster::apps::watch(&state.kube, &t.namespace)
        .map(move |event| match event {
            AppEvent::Upsert(mut app) if masked => {
                app.mask_env();
                AppEvent::Upsert(app)
            }
            other => other,
        })
        .boxed())
}

/// Logs en vivo de las réplicas de una App (incluye las que aparezcan después).
pub async fn logs(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<BoxStream<'static, LogEvent>> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Viewer).await?;
    // Confirmamos que la App existe antes de abrir el stream.
    cluster::apps::get(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))?;
    Ok(cluster::apps::logs(&state.kube, &t.namespace, name))
}

/// Reinicia todas las réplicas, una a una (sin cortar el servicio si hay más de una).
/// Sirve, por ejemplo, para tomar una imagen nueva publicada con la misma etiqueta.
pub async fn restart(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<AppView> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Developer).await?;
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(anyhow::Error::from)?;
    let patched = cluster::apps::patch_spec(
        &state.kube,
        &t.namespace,
        name,
        serde_json::json!({ "restartedAt": now }),
    )
    .await
    .map_err(|e| AppError::from(e).not_found_as("app"))?;
    Ok(view(&patched, t.role))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_apps_can_share_a_host_prefix() {
        // Por esto existe `ensure_host_available`.
        assert_eq!(
            host_prefix("web-acme", "shop"),
            host_prefix("web", "acme-shop")
        );
    }

    #[test]
    fn invalid_app_names_are_not_found() {
        assert!(matches!(
            app_name("x,app.kubernetes.io/name"),
            Err(AppError::NotFound("app"))
        ));
        assert!(app_name("web").is_ok());
    }

    fn app_with_secret() -> App {
        App::new(
            "api",
            AppSpec {
                image: "x".into(),
                port: 80,
                replicas: 1,
                env: vec![EnvVar {
                    name: "DATABASE_URL".into(),
                    value: "postgres://user:secret@db".into(),
                }],
                host: None,
                restarted_at: None,
            },
        )
    }

    #[test]
    fn viewers_do_not_see_env_values() {
        let app = app_with_secret();
        let as_viewer = view(&app, Role::Viewer);
        assert_eq!(as_viewer.env[0].name, "DATABASE_URL");
        assert!(!as_viewer.env[0].value.contains("secret"));

        let as_dev = view(&app, Role::Developer);
        assert!(as_dev.env[0].value.contains("secret"));
    }
}
