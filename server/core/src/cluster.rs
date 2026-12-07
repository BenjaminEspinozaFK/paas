//! Conexión a Kubernetes con una protección contra clusters equivocados.
//!
//! Fuera de un pod, solo se permite conectarse a un cluster local
//! (127.0.0.1 / localhost, como kind). Para usar un cluster remoto hay que
//! pedirlo explícitamente con `PAAS_ALLOW_REMOTE_CLUSTER=true`.
//! Así, ejecutar el binario por error nunca toca un cluster de producción.

use kube::{Client, Config};

pub const ALLOW_REMOTE_ENV: &str = "PAAS_ALLOW_REMOTE_CLUSTER";

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("could not load Kubernetes config: {0}")]
    Config(#[from] kube::config::InferConfigError),
    #[error("could not create Kubernetes client: {0}")]
    Client(#[from] kube::Error),
    #[error(
        "refusing to connect to remote cluster {0}: outside a pod only local clusters are allowed. \
         Use the project kubeconfig (`make ...` / `cargo run`) or set {ALLOW_REMOTE_ENV}=true"
    )]
    RemoteNotAllowed(String),
}

/// Infieren la configuración, valida el destino y devuelve el cliente y la URL del cluster.
pub async fn connect() -> Result<(Client, String), ConnectError> {
    let config = Config::infer().await?;
    let url = config.cluster_url.to_string();
    let in_cluster = std::env::var_os("KUBERNETES_SERVICE_HOST").is_some();
    let allowed = std::env::var(ALLOW_REMOTE_ENV).is_ok_and(|v| v == "true");
    if !in_cluster && !allowed && !is_local(config.cluster_url.host()) {
        return Err(ConnectError::RemoteNotAllowed(url));
    }
    Ok((Client::try_from(config)?, url))
}

fn is_local(host: Option<&str>) -> bool {
    matches!(host, Some("127.0.0.1" | "localhost" | "::1" | "[::1]"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_is_local() {
        assert!(is_local(Some("127.0.0.1")));
        assert!(is_local(Some("localhost")));
        assert!(is_local(Some("[::1]")));
        assert!(!is_local(Some("rke2.example.com")));
        assert!(!is_local(Some("10.0.0.1")));
        assert!(!is_local(None));
    }
}
