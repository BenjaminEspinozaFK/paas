//! Modelos del dominio. También definen la forma del JSON que ve el frontend
//! (`camelCase`), así que cambiar un campo aquí es cambiar el contrato de la API.

use paas_core::{App, AppIssue, AppPhase, EnvVar};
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
}

/// Estado de la sesión que consulta la UI al cargar.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    /// `true` si todavía no existe ningún usuario (primera instalación).
    pub needs_setup: bool,
    pub user: Option<User>,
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
    /// Oculta los valores de las variables (se mantienen los nombres).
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
        Self {
            name: app.name_any(),
            image: app.spec.image.clone(),
            port: app.spec.port,
            replicas: app.spec.replicas,
            ready_replicas: status.ready_replicas,
            env: app.spec.env.clone(),
            host: app.spec.host.clone(),
            // Sin status todavía = el operator aún no la procesa.
            phase: status.phase.unwrap_or(AppPhase::Pending),
            url: status.url,
            issue: status.issue,
            message: status.message,
            restarts: status.restarts,
            created_at: app
                .metadata
                .creation_timestamp
                .as_ref()
                .map(|t| t.0.to_string()),
        }
    }
}

/// Cambio observado en las Apps de un proyecto (stream en vivo).
#[derive(Debug)]
pub enum AppEvent {
    /// Empieza la lista completa.
    Reset,
    /// Alta o modificación.
    Upsert(AppView),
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
