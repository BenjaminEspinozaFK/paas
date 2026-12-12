//! Modelos del dominio. También definen la forma del JSON que ve el frontend
//! (`camelCase`), así que cambiar un campo aquí es cambiar el contrato de la API.

use paas_core::{
    App, AppIssue, AppPhase, Build, BuildPhase, BuildSummary, BuildTrigger, Database,
    DatabaseEngine, DatabasePhase, EnvVar, GitSource, Route,
};
use serde::Serialize;
use time::OffsetDateTime;
use uuid::Uuid;

use super::Role;

/// Usuario autenticado.
#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub is_admin: bool,
}

/// Usuario visto en el listado de administración.
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct UserRecord {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub is_admin: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Una organización vista por un usuario concreto (con su rol efectivo).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgAccess {
    #[serde(skip)]
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub role: Role,
    /// Fecha de término de la organización (sus proyectos se suspenden al vencer).
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

/// Organización en el listado de inicio.
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct OrgSummary {
    pub slug: String,
    pub name: String,
    pub role: String,
    pub project_count: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub user_id: Uuid,
    pub email: String,
    pub name: String,
    pub role: String,
}

/// Proyecto: un namespace aislado de Kubernetes.
#[derive(Clone, Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    #[serde(skip)]
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub namespace: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Fecha de término propia del proyecto (ver también la de la organización).
    #[serde(with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
    /// Cuota distinta a la de la plataforma, si un admin la ajustó.
    #[serde(skip)]
    #[sqlx(flatten)]
    pub quota_override: QuotaOverride,
}

/// Límites de recursos de un proyecto (cantidades de Kubernetes).
#[derive(Clone, Debug, PartialEq, serde::Deserialize, Serialize)]
pub struct Quota {
    /// Núcleos de CPU (límite total), p. ej. `4` o `1500m`.
    pub cpu: String,
    /// Memoria (límite total), p. ej. `4Gi`.
    pub memory: String,
    /// Espacio en volúmenes, p. ej. `10Gi`.
    pub storage: String,
    /// Réplicas (pods) a la vez.
    pub pods: i32,
}

/// Cuota guardada para un proyecto: `None` = valor por defecto.
#[derive(Clone, Debug, Default, PartialEq, sqlx::FromRow, serde::Deserialize)]
pub struct QuotaOverride {
    #[serde(rename = "cpu", default)]
    pub quota_cpu: Option<String>,
    #[serde(rename = "memory", default)]
    pub quota_memory: Option<String>,
    #[serde(rename = "storage", default)]
    pub quota_storage: Option<String>,
    #[serde(rename = "pods", default)]
    pub quota_pods: Option<i32>,
}

impl QuotaOverride {
    /// Cuota efectiva: lo ajustado, y el resto desde los valores por defecto.
    pub fn effective(&self, default: &Quota) -> Quota {
        Quota {
            cpu: self
                .quota_cpu
                .clone()
                .unwrap_or_else(|| default.cpu.clone()),
            memory: self
                .quota_memory
                .clone()
                .unwrap_or_else(|| default.memory.clone()),
            storage: self
                .quota_storage
                .clone()
                .unwrap_or_else(|| default.storage.clone()),
            pods: self.quota_pods.unwrap_or(default.pods),
        }
    }
}

/// Uso actual frente al límite, por recurso.
#[derive(Debug, Serialize)]
pub struct UsageItem {
    pub used: String,
    pub hard: String,
}

#[derive(Debug, Serialize)]
pub struct ProjectUsage {
    pub cpu: UsageItem,
    pub memory: UsageItem,
    pub storage: UsageItem,
    pub pods: UsageItem,
    /// Si la cuota es la de la plataforma o una ajustada para este proyecto.
    pub custom: bool,
}

/// Invitación por link (sin el token: ese solo se muestra al crearla).
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub id: Uuid,
    pub role: String,
    pub max_uses: Option<i32>,
    pub uses: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Invitación recién creada: incluye el token (única vez que se ve).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedInvite {
    #[serde(flatten)]
    pub invite: Invite,
    pub token: String,
}

/// Lo que ve quien abre un link de invitación.
#[derive(Debug, Serialize, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct InvitePreview {
    pub org_slug: String,
    pub org_name: String,
    pub role: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// Estado de la sesión que consulta la UI al cargar.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    /// `true` si todavía no existe ningún usuario (primera instalación).
    pub needs_setup: bool,
    pub user: Option<User>,
    /// Nombre del proveedor OIDC, si está configurado (para el botón de login).
    pub oidc: Option<String>,
}

/// Una App tal como la ve la UI.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppView {
    pub name: String,
    pub image: String,
    pub port: i32,
    pub replicas: i32,
    pub ready_replicas: i32,
    pub env: Vec<EnvVar>,
    pub host: Option<String>,
    pub auto_sleep: bool,
    /// Base de datos conectada.
    pub database: Option<String>,
    /// Repositorio desde el que se construye (si no usa una imagen fija).
    pub source: Option<GitSource>,
    pub latest_build: Option<BuildSummary>,
    pub routes: Vec<Route>,
    pub phase: AppPhase,
    pub url: Option<String>,
    /// Problema detectado por el operator (la UI lo explica).
    pub issue: Option<AppIssue>,
    pub message: Option<String>,
    pub restarts: i32,
    /// RFC 3339.
    pub created_at: Option<String>,
}

/// Valor que reemplaza a los valores ocultos de las variables de entorno.
pub const MASKED_VALUE: &str = "••••••••";

impl AppView {
    /// Oculta los valores de todas las variables (para lectores).
    pub fn mask_env(&mut self) {
        for var in &mut self.env {
            var.value = MASKED_VALUE.to_string();
        }
    }
}

impl From<&App> for AppView {
    fn from(app: &App) -> Self {
        use kube::ResourceExt;
        let status = app.status.clone().unwrap_or_default();
        // Si el operator todavía no procesa el último cambio del spec, el
        // status describe la versión anterior: mostramos "Desplegando".
        let outdated = matches!(
            (app.metadata.generation, status.observed_generation),
            (Some(generation), Some(observed)) if observed < generation
        );
        let (phase, issue, message) = match status.phase {
            // Sin status todavía = el operator aún no la procesa.
            None => (AppPhase::Pending, None, None),
            Some(_) if outdated => (
                AppPhase::Deploying,
                None,
                Some("applying changes".to_string()),
            ),
            Some(phase) => (phase, status.issue, status.message.clone()),
        };
        Self {
            name: app.name_any(),
            image: app.spec.image.clone(),
            port: app.spec.port,
            replicas: app.spec.replicas,
            ready_replicas: status.ready_replicas,
            env: app
                .spec
                .env
                .iter()
                .map(|var| EnvVar {
                    // Las secretas no guardan su valor en la App: se muestran ocultas.
                    value: if var.secret {
                        MASKED_VALUE.to_string()
                    } else {
                        var.value.clone()
                    },
                    ..var.clone()
                })
                .collect(),
            host: app.spec.host.clone(),
            auto_sleep: app.spec.auto_sleep,
            database: app.spec.database.clone(),
            source: app.spec.source.clone(),
            latest_build: app.status.as_ref().and_then(|s| s.latest_build.clone()),
            routes: app.spec.routes.clone(),
            phase,
            url: status.url,
            issue,
            message,
            restarts: status.restarts,
            created_at: app
                .metadata
                .creation_timestamp
                .as_ref()
                .map(|t| t.0.to_string()),
        }
    }
}

/// Una base de datos tal como la ve la UI.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseView {
    pub name: String,
    pub engine: DatabaseEngine,
    pub version: String,
    pub storage: String,
    pub phase: DatabasePhase,
    pub issue: Option<AppIssue>,
    pub message: Option<String>,
    /// Host y puerto para conectarse desde las Apps del proyecto.
    pub host: String,
    pub port: i32,
    /// RFC 3339.
    pub created_at: Option<String>,
}

impl From<&Database> for DatabaseView {
    fn from(db: &Database) -> Self {
        use kube::ResourceExt;
        let status = db.status.clone().unwrap_or_default();
        Self {
            name: db.name_any(),
            engine: db.spec.engine,
            version: db.spec.version.clone(),
            storage: db.spec.storage.clone(),
            phase: status.phase.unwrap_or(DatabasePhase::Pending),
            issue: status.issue,
            message: status.message,
            host: status.host.unwrap_or_else(|| db.name_any()),
            port: status.port.unwrap_or(paas_core::POSTGRES_PORT),
            created_at: db
                .metadata
                .creation_timestamp
                .as_ref()
                .map(|t| t.0.to_string()),
        }
    }
}

/// Credenciales de una base (solo para quienes pueden modificar apps).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseCredentials {
    pub host: String,
    pub port: String,
    pub user: String,
    pub password: String,
    pub database: String,
    pub url: String,
}

/// Un build tal como lo ve la UI.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildView {
    pub name: String,
    pub app: String,
    pub repo: String,
    pub branch: String,
    pub commit: String,
    pub trigger: BuildTrigger,
    pub phase: BuildPhase,
    pub message: Option<String>,
    pub author: Option<String>,
    /// Por qué falló, si falló.
    pub error: Option<String>,
    /// RFC 3339.
    pub created_at: Option<String>,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
}

impl From<&Build> for BuildView {
    fn from(build: &Build) -> Self {
        use kube::ResourceExt;
        let status = build.status.clone().unwrap_or_default();
        Self {
            name: build.name_any(),
            app: build.spec.app.clone(),
            repo: build.spec.repo.clone(),
            branch: build.spec.branch.clone(),
            commit: build.spec.commit.clone(),
            trigger: build.spec.trigger,
            phase: status.phase.unwrap_or(BuildPhase::Pending),
            message: build.spec.message.clone(),
            author: build.spec.author.clone(),
            error: status.message,
            created_at: build
                .metadata
                .creation_timestamp
                .as_ref()
                .map(|t| t.0.to_string()),
            started_at: status.started_at,
            finished_at: status.finished_at,
        }
    }
}

/// Cambio observado en los builds de un proyecto (stream en vivo).
#[derive(Debug)]
pub enum BuildEvent {
    Upsert(Box<Build>),
    Deleted(String),
}

/// Cambio observado en las bases de un proyecto (stream en vivo).
#[derive(Debug)]
pub enum DatabaseEvent {
    Reset,
    Upsert(Box<Database>),
    Deleted(String),
    Ready,
}

/// Cambio observado en las Apps de un proyecto (stream en vivo).
#[derive(Debug)]
pub enum AppEvent {
    /// Empieza la lista completa.
    Reset,
    /// Alta o modificación.
    Upsert(Box<AppView>),
    /// Baja (nombre de la App).
    Deleted(String),
    /// Terminó la carga inicial.
    Ready,
}

/// Evento del stream de logs de una App.
#[derive(Debug)]
pub enum LogEvent {
    /// Una línea escrita por una réplica.
    Line { pod: String, line: String },
    /// Empezó a correr una réplica nueva (o un contenedor reiniciado).
    PodStarted(String),
    /// Una réplica dejó de producir logs (terminó o se reinicia).
    PodEnded(String),
    /// Siguen las líneas del último intento de un contenedor que se cayó.
    PreviousAttempt(String),
    /// Terminó la carga inicial y no hay ninguna réplica corriendo.
    NoReplicas,
}
