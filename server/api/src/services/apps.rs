//! Apps de un proyecto: alta, cambios, baja y streams en vivo.

use std::collections::BTreeMap;

use futures::StreamExt;
use futures::stream::BoxStream;
use kube::{Resource, ResourceExt};
use paas_core::{App, AppSpec, EnvVar, GitSource, Route, SLEEPING_ANNOTATION};
use serde::{Deserialize, Deserializer, Serialize};

use crate::cluster;
use crate::domain::{AppEvent, AppView, LogEvent, MASKED_VALUE, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::services::{expiration, projects};
use crate::state::AppState;

/// Proyecto al que apunta la ruta, con el permiso mínimo ya verificado.
pub struct Target {
    pub namespace: String,
    pub role: Role,
    /// El proyecto o su organización ya vencieron.
    pub expired: bool,
}

impl Target {
    /// Error si el proyecto venció: se puede ver y borrar, pero no cambiar.
    pub fn ensure_active(&self) -> AppResult<()> {
        if self.expired {
            Err(AppError::Expired)
        } else {
            Ok(())
        }
    }
}

pub async fn target(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    min: Role,
) -> AppResult<Target> {
    let (org, project) = projects::access(state, user, org, project, min).await?;
    Ok(Target {
        expired: expiration::is_past(project.expires_at, org.expires_at),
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
    /// Imagen fija. Vacía si la App se construye desde `source`.
    #[serde(default)]
    pub image: String,
    /// Repositorio Git desde el que construir (en vez de una imagen fija).
    #[serde(default)]
    pub source: Option<GitSource>,
    #[serde(default = "default_port")]
    pub port: i32,
    #[serde(default = "default_replicas")]
    pub replicas: i32,
    #[serde(default)]
    pub env: Vec<EnvVar>,
    #[serde(default)]
    pub database: Option<String>,
    #[serde(default)]
    pub routes: Vec<Route>,
    /// Dormir sin visitas y despertar con la primera.
    #[serde(default, rename = "autoSleep")]
    pub auto_sleep: bool,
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

/// Comprueba que la base conectada y las Apps de destino de las rutas existan.
async fn check_links(
    state: &AppState,
    namespace: &str,
    app: &str,
    database: Option<&str>,
    routes: &[Route],
) -> AppResult<()> {
    validate::routes(app, routes)?;
    if let Some(db) = database
        && cluster::databases::get(&state.kube, namespace, db)
            .await?
            .is_none()
    {
        return Err(AppError::validation(
            "database",
            format!("database {db} does not exist in this project"),
        ));
    }
    if !routes.is_empty() {
        let apps: Vec<String> = cluster::apps::list(&state.kube, namespace)
            .await?
            .iter()
            .map(|a| a.name_any())
            .collect();
        if let Some(missing) = routes.iter().find(|r| !apps.contains(&r.app)) {
            return Err(AppError::validation(
                "routes",
                format!("app {} does not exist in this project", missing.app),
            ));
        }
    }
    Ok(())
}

/// El repo debe estar en un servidor Git permitido (ver `git_allowed_hosts`).
fn check_git_host(state: &AppState, source: &GitSource) -> AppResult<()> {
    let host = source
        .repo
        .strip_prefix("https://")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or_default();
    if state.config.git_allowed_hosts.iter().any(|h| h == host) {
        Ok(())
    } else {
        Err(AppError::validation(
            "repo",
            format!(
                "git host {host} is not allowed (allowed: {})",
                state.config.git_allowed_hosts.join(", ")
            ),
        ))
    }
}

/// Separa las variables secretas: en la App quedan sin valor y los valores van
/// al Secret `<app>-env`. Un valor vacío u oculto (`••••`) significa "no cambiar".
fn split_secrets(
    env: Vec<EnvVar>,
    existing: &BTreeMap<String, String>,
) -> (Vec<EnvVar>, BTreeMap<String, String>) {
    let mut secrets = BTreeMap::new();
    let unchanged = |value: &str| value.is_empty() || value == MASKED_VALUE;
    let spec_env = env
        .into_iter()
        .map(|var| {
            let previous = existing.get(&var.name);
            if var.secret {
                let value = match previous {
                    Some(old) if unchanged(&var.value) => old.clone(),
                    _ if var.value == MASKED_VALUE => String::new(),
                    _ => var.value,
                };
                secrets.insert(var.name.clone(), value);
                EnvVar {
                    value: String::new(),
                    ..var
                }
            } else if var.value == MASKED_VALUE {
                // Era secreta y la volvieron normal sin escribir un valor nuevo.
                EnvVar {
                    value: previous.cloned().unwrap_or_default(),
                    ..var
                }
            } else {
                var
            }
        })
        .collect();
    (spec_env, secrets)
}

pub async fn create(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    input: CreateApp,
) -> AppResult<AppView> {
    let t = target(state, user, org, project, Role::Developer).await?;
    t.ensure_active()?;
    validate::slug("name", &input.name, 40)?;
    let source = input.source.map(validate::git_source).transpose()?;
    if let Some(source) = &source {
        check_git_host(state, source)?;
    }
    // Con repositorio, la imagen la pone la plataforma tras el primer build.
    let image = (source.is_none()).then_some(input.image.as_str());
    validate::app_spec(image, input.port, input.replicas, &input.env)?;
    if let Some(image) = image {
        validate::internal_image(image, &state.config.registry, &t.namespace)?;
    }
    check_links(
        state,
        &t.namespace,
        &input.name,
        input.database.as_deref(),
        &input.routes,
    )
    .await?;
    // Apps y bases comparten nombres de Service dentro del proyecto.
    if cluster::databases::get(&state.kube, &t.namespace, &input.name)
        .await?
        .is_some()
    {
        return Err(AppError::Conflict(
            "a database with that name already exists".into(),
        ));
    }
    ensure_host_available(state, &input.name, &t.namespace).await?;

    let (env, secrets) = split_secrets(input.env, &BTreeMap::new());
    // El Secret va antes que la App, para que las réplicas lo encuentren al arrancar.
    if !secrets.is_empty() {
        cluster::secrets::apply_app_env(&state.kube, &t.namespace, &input.name, &secrets, None)
            .await?;
    }

    let app = App::new(
        &input.name,
        AppSpec {
            image: if source.is_some() {
                String::new()
            } else {
                input.image.trim().to_string()
            },
            source,
            port: input.port,
            replicas: input.replicas,
            env,
            database: input.database,
            routes: input.routes,
            auto_sleep: input.auto_sleep,
            // El dominio lo genera siempre el operator: un usuario no puede
            // elegir uno arbitrario (por ejemplo, el de otra organización).
            host: None,
            restarted_at: None,
        },
    );
    let created = match cluster::apps::create(&state.kube, &t.namespace, &app).await {
        Ok(created) => created,
        Err(e) => {
            if !secrets.is_empty() {
                let _ =
                    cluster::secrets::delete_app_env(&state.kube, &t.namespace, &input.name).await;
            }
            return Err(AppError::from(e).conflict_as("an app with that name already exists"));
        }
    };
    // Ahora que la App existe, el Secret pasa a ser suyo: se borra con ella.
    if !secrets.is_empty() {
        cluster::secrets::apply_app_env(
            &state.kube,
            &t.namespace,
            &input.name,
            &secrets,
            created.controller_owner_ref(&()),
        )
        .await?;
    }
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
    /// Ausente: sin cambios. `null`: desconectar. Un nombre: conectar.
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub database: Option<Option<String>>,
    /// Ausente: sin cambios. `null`: dejar de construir desde Git (usar `image`).
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source: Option<Option<GitSource>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routes: Option<Vec<Route>>,
    #[serde(rename = "autoSleep", skip_serializing_if = "Option::is_none")]
    pub auto_sleep: Option<bool>,
}

/// Distingue un campo ausente (`None`) de uno enviado como `null` (`Some(None)`).
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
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
    t.ensure_active()?;
    let current = cluster::apps::get(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))?;
    let mut input = input;
    if let Some(Some(source)) = input.source.take() {
        let source = validate::git_source(source)?;
        check_git_host(state, &source)?;
        input.source = Some(Some(source));
    } else if let Some(None) = input.source {
        input.source = Some(None);
    }
    let has_source = match &input.source {
        Some(choice) => choice.is_some(),
        None => current.spec.source.is_some(),
    };
    // Validamos el resultado final: lo enviado combinado con lo actual.
    let image = input.image.as_deref().unwrap_or(&current.spec.image);
    if let Some(new_image) = &input.image {
        validate::internal_image(new_image, &state.config.registry, &t.namespace)?;
    }
    validate::app_spec(
        (!has_source).then_some(image),
        input.port.unwrap_or(current.spec.port),
        input.replicas.unwrap_or(current.spec.replicas),
        input.env.as_deref().unwrap_or(&current.spec.env),
    )?;

    let database = match &input.database {
        Some(choice) => choice.as_deref(),
        None => current.spec.database.as_deref(),
    };
    let routes = input.routes.as_deref().unwrap_or(&current.spec.routes);
    check_links(state, &t.namespace, name, database, routes).await?;

    let mut secrets = None;
    if let Some(env) = input.env.take() {
        let existing = cluster::secrets::app_env(&state.kube, &t.namespace, name).await?;
        let (env, values) = split_secrets(env, &existing);
        input.env = Some(env);
        secrets = Some(values);
    }
    // Primero los secretos: así las réplicas nuevas ya los encuentran.
    match &secrets {
        Some(values) if !values.is_empty() => {
            cluster::secrets::apply_app_env(
                &state.kube,
                &t.namespace,
                name,
                values,
                current.controller_owner_ref(&()),
            )
            .await?
        }
        Some(_) => cluster::secrets::delete_app_env(&state.kube, &t.namespace, name).await?,
        None => {}
    }

    let patch = serde_json::to_value(&input).map_err(anyhow::Error::from)?;
    let mut patched = cluster::apps::patch_spec(&state.kube, &t.namespace, name, patch).await?;
    // Sin autoSleep, una app dormida se despierta enseguida.
    if input.auto_sleep == Some(false) && patched.annotations().contains_key(SLEEPING_ANNOTATION) {
        patched =
            cluster::apps::annotate(&state.kube, &t.namespace, name, SLEEPING_ANNOTATION, None)
                .await?;
    }
    Ok(view(&patched, t.role))
}

/// Despierta una App dormida. Cualquiera que pueda verla puede hacerlo (visitar
/// su URL hace lo mismo).
pub async fn wake(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<AppView> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Viewer).await?;
    t.ensure_active()?;
    let app = cluster::apps::annotate(&state.kube, &t.namespace, name, SLEEPING_ANNOTATION, None)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))?;
    Ok(view(&app, t.role))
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
    t.ensure_active()?;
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
                source: None,
                port: 80,
                replicas: 1,
                env: vec![EnvVar {
                    name: "DATABASE_URL".into(),
                    value: "postgres://user:secret@db".into(),
                    secret: false,
                }],
                host: None,
                restarted_at: None,
                database: None,
                routes: vec![],
                auto_sleep: false,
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

    fn var(name: &str, value: &str, secret: bool) -> EnvVar {
        EnvVar {
            name: name.into(),
            value: value.into(),
            secret,
        }
    }

    #[test]
    fn secret_values_never_stay_in_the_app() {
        let (env, secrets) = split_secrets(
            vec![var("MODE", "prod", false), var("TOKEN", "abc", true)],
            &BTreeMap::new(),
        );
        assert_eq!(env[0].value, "prod");
        assert_eq!(env[1].value, "", "el valor secreto no se guarda en la App");
        assert!(env[1].secret);
        assert_eq!(secrets["TOKEN"], "abc");
        assert!(!secrets.contains_key("MODE"));
    }

    #[test]
    fn empty_or_masked_secret_keeps_previous_value() {
        let existing = BTreeMap::from([("TOKEN".to_string(), "old".to_string())]);
        for sent in ["", MASKED_VALUE] {
            let (_, secrets) = split_secrets(vec![var("TOKEN", sent, true)], &existing);
            assert_eq!(secrets["TOKEN"], "old");
        }
        let (_, secrets) = split_secrets(vec![var("TOKEN", "new", true)], &existing);
        assert_eq!(secrets["TOKEN"], "new");
    }

    #[test]
    fn removed_secret_is_dropped() {
        let existing = BTreeMap::from([("TOKEN".to_string(), "old".to_string())]);
        let (_, secrets) = split_secrets(vec![var("MODE", "x", false)], &existing);
        assert!(secrets.is_empty());
    }

    #[test]
    fn secret_shown_masked_and_database_null_means_disconnect() {
        let mut app = app_with_secret();
        app.spec.env.push(var("TOKEN", "", true));
        let v = view(&app, Role::Developer);
        assert_eq!(v.env[1].value, MASKED_VALUE);

        let none: UpdateApp = serde_json::from_str("{}").unwrap();
        assert!(none.database.is_none());
        let disconnect: UpdateApp = serde_json::from_str(r#"{"database":null}"#).unwrap();
        assert_eq!(disconnect.database, Some(None));
        assert_eq!(
            serde_json::to_string(&disconnect).unwrap(),
            r#"{"database":null}"#
        );
    }

    #[test]
    fn outdated_status_is_shown_as_deploying() {
        use paas_core::{AppIssue, AppPhase, AppStatus};
        let mut app = app_with_secret();
        app.metadata.generation = Some(3);
        app.status = Some(AppStatus {
            phase: Some(AppPhase::Running),
            observed_generation: Some(2),
            ..Default::default()
        });
        assert_eq!(view(&app, Role::Developer).phase, AppPhase::Deploying);

        app.status = Some(AppStatus {
            phase: Some(AppPhase::Failed),
            issue: Some(AppIssue::CrashLooping),
            observed_generation: Some(3),
            ..Default::default()
        });
        let v = view(&app, Role::Developer);
        assert_eq!(v.phase, AppPhase::Failed);
        assert_eq!(v.issue, Some(AppIssue::CrashLooping));
    }
}
