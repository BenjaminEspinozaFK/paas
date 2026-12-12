//! paas-operator: observa los recursos `App` y crea lo necesario para servirlos.
//!
//! Uso:
//!   paas-operator        ejecuta el operator
//!   paas-operator crd    imprime los CRDs en YAML (para `kubectl apply -f -`)

mod builder;
mod builds;
mod config;
mod controller;
mod database;
mod diagnose;
mod resources;
mod sleep;
mod status;

use kube::CustomResourceExt;
use paas_core::{App, Build, Database};
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("crd") => {
            print!("{}", serde_yaml::to_string(&App::crd())?);
            println!("---");
            print!("{}", serde_yaml::to_string(&Database::crd())?);
            println!("---");
            print!("{}", serde_yaml::to_string(&Build::crd())?);
            return Ok(());
        }
        Some(other) => anyhow::bail!("comando desconocido: {other} (usa `crd` o ninguno)"),
        None => {}
    }

    install_tls_provider();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,kube=warn")),
        )
        .init();

    let config = config::Config::from_env()?;
    // Rechaza clusters remotos salvo permiso explícito (ver paas_core::cluster).
    let (client, cluster) = paas_core::cluster::connect().await?;
    info!(%cluster, base_domain = %config.base_domain, "conectado a Kubernetes");

    controller::run(client, config).await
}

/// TLS de las conexiones salientes (GitHub, repos git) con `ring`, el mismo
/// backend que usa el cliente de Kubernetes. rustls lo marca como obsoleto
/// porque `ring` no tiene intercambio de claves post-cuántico; migrar a
/// `aws-lc-rs` queda pendiente para hacerlo en todo el proyecto a la vez.
#[allow(deprecated)]
fn install_tls_provider() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
