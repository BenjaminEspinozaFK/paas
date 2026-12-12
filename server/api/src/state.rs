use std::sync::Arc;

use kube::Client;
use paas_core::github::GitHubApp;
use sqlx::PgPool;

use crate::config::Config;
use crate::limits::Limits;
use crate::services::oidc::OidcClient;

/// Estado compartido por todos los handlers (barato de clonar).
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub kube: Client,
    pub config: Arc<Config>,
    /// Cliente HTTP para repos git y la API de GitHub.
    pub http: reqwest::Client,
    /// GitHub App para repos privados (opcional).
    pub github: Option<Arc<GitHubApp>>,
    /// Login con OIDC (opcional).
    pub oidc: Option<Arc<OidcClient>>,
    /// Límites de intentos (login, registro).
    pub limits: Arc<Limits>,
}
