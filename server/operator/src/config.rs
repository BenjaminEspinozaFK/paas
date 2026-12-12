//! Configuración del operator, leída desde variables de entorno.
//! Nada específico de una instalación (dominios, clases de ingress…) va en el código.

use std::sync::Arc;

use anyhow::Context as _;
use paas_core::DEFAULT_REGISTRY;
use paas_core::github::GitHubApp;

#[derive(Clone, Debug)]
pub struct Config {
    /// Dominio base para las URLs generadas: `<app>-<namespace>.<base_domain>`.
    pub base_domain: String,
    /// IngressClass a usar. `None` = la clase por defecto del cluster.
    pub ingress_class: Option<String>,
    /// `http` o `https`, solo para construir la URL que se muestra en el status.
    pub url_scheme: String,
    /// Puerto público si no es el estándar (en local, 8080).
    pub public_port: Option<u16>,
    /// Namespace del controlador de ingress: el único de afuera que puede
    /// enviar tráfico a las apps de un proyecto (ver `resources::network_policy`).
    pub ingress_namespace: String,
    /// Controlador de ingress (`traefik` habilita quitar prefijos en las rutas).
    pub ingress_controller: String,
    /// Registry donde se publican las imágenes construidas.
    pub registry: String,
    /// El registry habla HTTP (registry interno de desarrollo).
    pub registry_insecure: bool,
    /// Namespace donde corren los Jobs de build.
    pub builds_namespace: String,
    pub buildkit_image: String,
    /// Cada cuánto revisar las ramas con autodeploy (0 = no revisar; solo webhook).
    pub git_poll_seconds: u64,
    /// GitHub App para repos privados (opcional).
    pub github: Option<Arc<GitHubApp>>,
    /// Auto-apagado; `None` si falta lo necesario para despertar las apps.
    pub sleep: Option<SleepConfig>,
}

/// Auto-apagado de las apps con `autoSleep`.
#[derive(Clone, Debug)]
pub struct SleepConfig {
    /// El "despertador" de la API (`host:puerto`), adonde apunta el Ingress de
    /// una app dormida. La API debe correr dentro del cluster.
    pub waker_host: String,
    pub waker_port: i32,
    /// Service de métricas Prometheus del Ingress (`nombre:puerto`, en
    /// `ingress_namespace`), de donde salen las visitas de cada app.
    pub metrics_service: String,
    /// Minutos sin visitas antes de dormir.
    pub idle_minutes: u64,
}

impl SleepConfig {
    fn from_env() -> anyhow::Result<Option<Self>> {
        let Some(waker) = std::env::var("PAAS_WAKER").ok().filter(|v| !v.is_empty()) else {
            return Ok(None);
        };
        let (host, port) = waker
            .rsplit_once(':')
            .context("PAAS_WAKER debe ser host:puerto")?;
        Ok(Some(Self {
            waker_host: host.to_string(),
            waker_port: port.parse().context("PAAS_WAKER: puerto inválido")?,
            metrics_service: env_or("PAAS_INGRESS_METRICS", "traefik-metrics:9100"),
            idle_minutes: env_or("PAAS_AUTO_SLEEP_MINUTES", "30")
                .parse()
                .context("PAAS_AUTO_SLEEP_MINUTES debe ser un número")?,
        }))
    }
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let public_port = match std::env::var("PAAS_PUBLIC_PORT") {
            Ok(v) if !v.is_empty() => {
                Some(v.parse().context("PAAS_PUBLIC_PORT debe ser un número")?)
            }
            _ => None,
        };
        Ok(Self {
            base_domain: env_or("PAAS_BASE_DOMAIN", "localhost"),
            ingress_class: std::env::var("PAAS_INGRESS_CLASS")
                .ok()
                .filter(|v| !v.is_empty()),
            url_scheme: env_or("PAAS_URL_SCHEME", "http"),
            public_port,
            ingress_namespace: env_or("PAAS_INGRESS_NAMESPACE", "traefik"),
            ingress_controller: env_or("PAAS_INGRESS_CONTROLLER", "traefik"),
            registry: env_or("PAAS_REGISTRY", DEFAULT_REGISTRY),
            registry_insecure: env_or("PAAS_REGISTRY_INSECURE", "true") == "true",
            builds_namespace: env_or("PAAS_BUILDS_NAMESPACE", "paas-builds"),
            buildkit_image: env_or("PAAS_BUILDKIT_IMAGE", "moby/buildkit:v0.35.1-rootless"),
            git_poll_seconds: env_or("PAAS_GIT_POLL_SECONDS", "60")
                .parse()
                .context("PAAS_GIT_POLL_SECONDS debe ser un número")?,
            github: paas_core::github::from_env()
                .map_err(|e| anyhow::anyhow!("GitHub App: {e}"))?
                .map(Arc::new),
            sleep: SleepConfig::from_env()?,
        })
    }

    /// Dominio de una App: el que pidió el usuario o uno generado.
    pub fn host_for(&self, app: &str, namespace: &str, requested: Option<&str>) -> String {
        match requested {
            Some(host) if !host.is_empty() => host.to_string(),
            _ => format!("{app}-{namespace}.{}", self.base_domain),
        }
    }

    /// URL pública con la que se llega a un host.
    pub fn url_for(&self, host: &str) -> String {
        let default_port = matches!(
            (self.url_scheme.as_str(), self.public_port),
            (_, None) | ("http", Some(80)) | ("https", Some(443))
        );
        match self.public_port {
            Some(port) if !default_port => format!("{}://{host}:{port}", self.url_scheme),
            _ => format!("{}://{host}", self.url_scheme),
        }
    }
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

#[cfg(test)]
pub(crate) fn test_config() -> Config {
    Config {
        base_domain: "localhost".into(),
        ingress_class: None,
        url_scheme: "http".into(),
        public_port: Some(8080),
        ingress_namespace: "traefik".into(),
        ingress_controller: "traefik".into(),
        registry: "reg:5000".into(),
        registry_insecure: true,
        builds_namespace: "paas-builds".into(),
        buildkit_image: "moby/buildkit:test".into(),
        git_poll_seconds: 60,
        github: None,
        sleep: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_host_when_not_requested() {
        let cfg = test_config();
        assert_eq!(cfg.host_for("web", "team-a", None), "web-team-a.localhost");
        assert_eq!(
            cfg.host_for("web", "team-a", Some("")),
            "web-team-a.localhost"
        );
        assert_eq!(
            cfg.host_for("web", "team-a", Some("mi.app.cl")),
            "mi.app.cl"
        );
    }

    #[test]
    fn url_includes_only_non_default_ports() {
        let mut cfg = test_config();
        assert_eq!(cfg.url_for("a.localhost"), "http://a.localhost:8080");
        cfg.public_port = Some(80);
        assert_eq!(cfg.url_for("a.localhost"), "http://a.localhost");
        cfg.public_port = None;
        cfg.url_scheme = "https".into();
        assert_eq!(cfg.url_for("a.cl"), "https://a.cl");
    }
}
