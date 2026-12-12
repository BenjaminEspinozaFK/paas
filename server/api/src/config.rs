//! Configuración de la API, leída desde variables de entorno.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context as _;
use paas_core::DEFAULT_REGISTRY;

use crate::domain::Quota;

#[derive(Clone)]
pub struct Config {
    pub addr: SocketAddr,
    /// Despertador de las apps dormidas: recibe sus visitas desde el Ingress.
    pub waker_addr: SocketAddr,
    pub database_url: String,
    /// Carpeta con el frontend compilado (`client/build`, relativa a donde se ejecuta). Si no existe, solo se sirve la API.
    pub web_dir: PathBuf,
    /// Marca la cookie de sesión como `Secure` (obligatorio detrás de HTTPS).
    pub secure_cookies: bool,
    /// Duración de una sesión en horas.
    pub session_hours: i64,
    /// Registry donde se publican las imágenes construidas (igual que el operator).
    pub registry: String,
    /// Namespace donde corren los Jobs de build (para leer sus logs).
    pub builds_namespace: String,
    /// Secreto compartido con GitHub para verificar los webhooks. Sin él, el
    /// endpoint de webhooks está desactivado.
    pub github_webhook_secret: Option<String>,
    /// Login con un proveedor OpenID Connect (opcional).
    pub oidc: Option<OidcConfig>,
    /// Servidores Git desde los que se puede construir. La plataforma hace
    /// peticiones a la URL del repo: limitar los hosts evita que se use para
    /// sondear servicios internos (SSRF).
    pub git_allowed_hosts: Vec<String>,
    /// Cuota por defecto de cada proyecto.
    pub default_quota: Quota,
    /// Confiar en `X-Forwarded-For` (la API está detrás de un proxy como Traefik).
    pub trust_proxy: bool,
}

/// Proveedor OIDC (Google, Microsoft, Keycloak, Authentik, Dex…).
#[derive(Clone)]
pub struct OidcConfig {
    /// URL del emisor, p. ej. `https://accounts.google.com`.
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// URL de vuelta registrada en el proveedor: `<panel>/api/v1/auth/oidc/callback`.
    pub redirect_url: String,
    /// Nombre que se muestra en el botón ("Entrar con …").
    pub name: String,
    /// Dominios de correo que pueden crear cuenta al entrar por primera vez
    /// (p. ej. `uct.cl`). Vacío = solo con invitación.
    pub allowed_domains: Vec<String>,
}

impl OidcConfig {
    fn from_env() -> Option<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Some(Self {
            issuer: var("PAAS_OIDC_ISSUER")?.trim_end_matches('/').to_string(),
            client_id: var("PAAS_OIDC_CLIENT_ID")?,
            client_secret: var("PAAS_OIDC_CLIENT_SECRET")?,
            redirect_url: var("PAAS_OIDC_REDIRECT_URL")
                .unwrap_or_else(|| "http://127.0.0.1:8090/api/v1/auth/oidc/callback".to_string()),
            name: var("PAAS_OIDC_NAME").unwrap_or_else(|| "SSO".to_string()),
            allowed_domains: var("PAAS_OIDC_ALLOWED_DOMAINS")
                .map(|v| {
                    v.split(',')
                        .map(|d| d.trim().to_lowercase())
                        .filter(|d| !d.is_empty())
                        .collect()
                })
                .unwrap_or_default(),
        })
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            addr: env_or("PAAS_API_ADDR", "127.0.0.1:8090")
                .parse()
                .context("PAAS_API_ADDR inválida")?,
            waker_addr: env_or("PAAS_WAKER_ADDR", "127.0.0.1:8091")
                .parse()
                .context("PAAS_WAKER_ADDR inválida")?,
            database_url: env_or("DATABASE_URL", "postgres://paas:paas@127.0.0.1:5433/paas"),
            web_dir: env_or("PAAS_WEB_DIR", "client/build").into(),
            secure_cookies: env_or("PAAS_SECURE_COOKIES", "false") == "true",
            session_hours: env_or("PAAS_SESSION_HOURS", "168")
                .parse()
                .context("PAAS_SESSION_HOURS debe ser un número")?,
            registry: env_or("PAAS_REGISTRY", DEFAULT_REGISTRY),
            builds_namespace: env_or("PAAS_BUILDS_NAMESPACE", "paas-builds"),
            github_webhook_secret: std::env::var("PAAS_GITHUB_WEBHOOK_SECRET")
                .ok()
                .filter(|v| !v.is_empty()),
            oidc: OidcConfig::from_env(),
            git_allowed_hosts: env_or(
                "PAAS_GIT_ALLOWED_HOSTS",
                "github.com,gitlab.com,bitbucket.org,codeberg.org",
            )
            .split(',')
            .map(|h| h.trim().to_lowercase())
            .filter(|h| !h.is_empty())
            .collect(),
            default_quota: Quota {
                cpu: env_or("PAAS_PROJECT_CPU", "4"),
                memory: env_or("PAAS_PROJECT_MEMORY", "4Gi"),
                storage: env_or("PAAS_PROJECT_STORAGE", "10Gi"),
                pods: env_or("PAAS_PROJECT_PODS", "20")
                    .parse()
                    .context("PAAS_PROJECT_PODS debe ser un número")?,
            },
            trust_proxy: env_or("PAAS_TRUST_PROXY", "false") == "true",
        })
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}
