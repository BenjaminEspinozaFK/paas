//! Configuración de la API, leída desde variables de entorno.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context as _;

#[derive(Clone, Debug)]
pub struct Config {
    pub addr: SocketAddr,
    pub database_url: String,
    /// Carpeta con el frontend compilado (`client/build`, relativa a donde se ejecuta). Si no existe, solo se sirve la API.
    pub web_dir: PathBuf,
    /// Marca la cookie de sesión como `Secure` (obligatorio detrás de HTTPS).
    pub secure_cookies: bool,
    /// Duración de una sesión en horas.
    pub session_hours: i64,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            addr: env_or("PAAS_API_ADDR", "127.0.0.1:8090")
                .parse()
                .context("PAAS_API_ADDR inválida")?,
            database_url: env_or("DATABASE_URL", "postgres://paas:paas@127.0.0.1:5433/paas"),
            web_dir: env_or("PAAS_WEB_DIR", "client/build").into(),
            secure_cookies: env_or("PAAS_SECURE_COOKIES", "false") == "true",
            session_hours: env_or("PAAS_SESSION_HOURS", "168")
                .parse()
                .context("PAAS_SESSION_HOURS debe ser un número")?,
        })
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}
