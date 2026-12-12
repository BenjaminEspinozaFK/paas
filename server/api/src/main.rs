//! paas-api: la API HTTP de la plataforma y el servidor del frontend.
//!
//! Arquitectura en capas (las dependencias van solo hacia abajo):
//!
//! ```text
//! routes        mapa de URLs
//!   └─ http          handlers: petición → servicio → respuesta
//!        └─ services      reglas de negocio y permisos
//!             ├─ repositories   SQL (Postgres)
//!             └─ cluster        Kubernetes (namespaces, Apps)
//!                  └─ domain         modelos y validaciones
//! ```

mod cluster;
mod config;
mod domain;
mod error;
mod http;
mod limits;
mod repositories;
mod routes;
mod services;
mod state;

use std::sync::Arc;
use std::time::Duration;

use sqlx::postgres::PgPoolOptions;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    install_tls_provider();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,tower_http=warn")),
        )
        .init();

    let config = Config::from_env()?;

    // Rechaza clusters remotos salvo permiso explícito (ver paas_core::cluster).
    let (kube, cluster) = paas_core::cluster::connect().await?;
    info!(%cluster, "conectado a Kubernetes");

    let db = PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(5))
        .connect(&config.database_url)
        .await
        .map_err(|e| {
            anyhow::anyhow!("no se pudo conectar a Postgres ({e}). ¿Ejecutaste `make db`?")
        })?;
    sqlx::migrate!("./migrations").run(&db).await?;
    info!("base de datos lista");

    // Limpieza periódica de sesiones vencidas.
    let purge_db = db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3600));
        loop {
            tick.tick().await;
            if let Err(e) = repositories::sessions::purge_expired(&purge_db).await {
                warn!(error = %e, "no se pudieron limpiar sesiones");
            }
        }
    });

    let addr = config.addr;
    let github = paas_core::github::from_env()
        .map_err(|e| anyhow::anyhow!("GitHub App: {e}"))?
        .map(Arc::new);
    if github.is_some() {
        info!("GitHub App configurada: se pueden usar repos privados");
    }
    let oidc = config.oidc.clone().map(|c| {
        info!(issuer = %c.issuer, "login OIDC configurado");
        Arc::new(services::oidc::OidcClient::new(c))
    });
    let state = AppState {
        db,
        kube,
        config: Arc::new(config),
        http: paas_core::git::http_client(),
        github,
        oidc,
        limits: Arc::new(limits::Limits::default()),
    };
    // Cuotas y límites para todos los proyectos (idempotente).
    match services::projects::apply_all_policies(&state).await {
        Ok(n) => info!(proyectos = n, "cuotas aplicadas"),
        Err(e) => warn!(error = %e, "no se pudieron aplicar las cuotas"),
    }

    // Limpieza periódica de los contadores de intentos.
    let limits = state.limits.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(300));
        loop {
            tick.tick().await;
            limits.purge();
        }
    });

    // Expiración: suspende lo vencido y reactiva lo extendido (la primera vuelta
    // corre al arrancar). Cada minuto basta: las fechas se fijan por día.
    let expiry_state = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        loop {
            tick.tick().await;
            if let Err(e) = services::expiration::sync(&expiry_state).await {
                warn!(error = %e, "no se pudo aplicar la expiración");
            }
        }
    });

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let waker_addr = state.config.waker_addr;
    let waker_listener = tokio::net::TcpListener::bind(waker_addr).await?;
    info!("API escuchando en http://{addr}");
    info!("despertador de apps en http://{waker_addr}");
    // Con la dirección de cada conexión (para el límite de intentos por IP).
    let api = axum::serve(
        listener,
        routes::router(state.clone()).into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal());
    let waker =
        axum::serve(waker_listener, routes::waker(state)).with_graceful_shutdown(shutdown_signal());
    tokio::try_join!(api.into_future(), waker.into_future())?;
    Ok(())
}

/// Ctrl+C en local; SIGTERM en Kubernetes (lo que envía al detener un pod).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {},
        () = term => {},
    }
    info!("apagando…");
}

/// TLS de las conexiones salientes (GitHub, repos git) con `ring`, el mismo
/// backend que usa el cliente de Kubernetes. rustls lo marca como obsoleto
/// porque `ring` no tiene intercambio de claves post-cuántico; migrar a
/// `aws-lc-rs` queda pendiente para hacerlo en todo el proyecto a la vez.
#[allow(deprecated)]
fn install_tls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
