//! Auto-apagado: las Apps con `autoSleep` se duermen tras un rato sin visitas.
//!
//! Las visitas salen de las métricas Prometheus del controlador de ingress
//! (`traefik_service_requests_total`, leídas por el proxy de la API de
//! Kubernetes, así funciona igual dentro y fuera del cluster). Dormir es poner
//! la anotación `paas.dev/sleeping`: el Deployment baja a 0 réplicas y el
//! Ingress pasa al despertador de la API, que la quita en la próxima visita.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use k8s_openapi::jiff::Timestamp;
use kube::api::{ListParams, Patch, PatchParams};
use kube::{Api, ResourceExt};
use paas_core::{App, SLEEPING_ANNOTATION, SUSPENDED_ANNOTATION};
use serde_json::json;
use tracing::{info, warn};

use crate::controller::Context;

/// Cada cuánto se revisan las visitas.
const CHECK_EVERY: Duration = Duration::from_secs(60);

/// Último contador de visitas visto de una App y desde cuándo no cambia.
struct Activity {
    requests: f64,
    since: Instant,
}

pub async fn run(ctx: Arc<Context>) {
    let Some(sleep) = ctx.config.sleep.clone() else {
        info!("auto-apagado desactivado (falta PAAS_WAKER: la API debe correr en el cluster)");
        return;
    };
    let idle = Duration::from_secs(sleep.idle_minutes * 60);
    info!(minutos = sleep.idle_minutes, "auto-apagado activo");
    let mut activity: HashMap<String, Activity> = HashMap::new();
    let mut tick = tokio::time::interval(CHECK_EVERY);
    loop {
        tick.tick().await;
        if let Err(e) = check(&ctx, &sleep.metrics_service, idle, &mut activity).await {
            warn!(error = %e, "no se pudo revisar la actividad de las apps");
        }
    }
}

async fn check(
    ctx: &Context,
    metrics_service: &str,
    idle: Duration,
    activity: &mut HashMap<String, Activity>,
) -> anyhow::Result<()> {
    let path = format!(
        "/api/v1/namespaces/{}/services/{metrics_service}/proxy/metrics",
        ctx.config.ingress_namespace
    );
    let text = ctx
        .client
        .request_text(http::Request::get(path).body(Vec::new())?)
        .await?;
    let requests = requests_by_service(&text);

    let now = Instant::now();
    let apps = Api::<App>::all(ctx.client.clone())
        .list(&ListParams::default())
        .await?
        .items;
    let mut seen = Vec::with_capacity(apps.len());
    for app in &apps {
        let namespace = app.namespace().unwrap_or_default();
        let name = app.name_any();
        let sleeping = app.annotations().contains_key(SLEEPING_ANNOTATION);
        if !app.spec.auto_sleep {
            // Le quitaron el autoSleep mientras dormía: la despertamos.
            if sleeping {
                set_sleeping(ctx, &namespace, &name, false).await?;
            }
            continue;
        }
        let key = format!("{namespace}/{name}");
        let count = requests
            .get(&traefik_service(&namespace, &name))
            .copied()
            .unwrap_or(0.0);
        let entry = activity.entry(key.clone()).or_insert(Activity {
            requests: count,
            since: now,
        });
        seen.push(key);
        // Visitas nuevas, o apagada por otra razón: el reloj vuelve a empezar
        // (así, al despertar, tiene un intervalo completo antes de dormirse).
        let off = sleeping
            || app.spec.replicas == 0
            || app.annotations().contains_key(SUSPENDED_ANNOTATION);
        if count != entry.requests || off {
            *entry = Activity {
                requests: count,
                since: now,
            };
            continue;
        }
        if now.duration_since(entry.since) >= idle {
            set_sleeping(ctx, &namespace, &name, true).await?;
            info!(app = %name, %namespace, "app dormida por falta de visitas");
        }
    }
    activity.retain(|key, _| seen.contains(key));
    Ok(())
}

async fn set_sleeping(ctx: &Context, namespace: &str, name: &str, on: bool) -> kube::Result<()> {
    let value = if on {
        json!(Timestamp::now().to_string())
    } else {
        json!(null)
    };
    Api::<App>::namespaced(ctx.client.clone(), namespace)
        .patch(
            name,
            &PatchParams::default(),
            &Patch::Merge(json!({ "metadata": { "annotations": { SLEEPING_ANNOTATION: value } } })),
        )
        .await
        .map(|_| ())
}

/// Nombre que Traefik le da al Service de una App publicada por Ingress
/// (`<namespace>-<service>-<puerto>@kubernetes`; el puerto se llama `http`).
fn traefik_service(namespace: &str, app: &str) -> String {
    format!("{namespace}-{app}-http@kubernetes")
}

/// Suma `traefik_service_requests_total` por servicio (todas las respuestas,
/// métodos y protocolos) a partir del formato de texto de Prometheus.
fn requests_by_service(metrics: &str) -> HashMap<String, f64> {
    let mut totals = HashMap::new();
    for line in metrics.lines() {
        let Some(rest) = line.strip_prefix("traefik_service_requests_total{") else {
            continue;
        };
        let Some((labels, value)) = rest.rsplit_once("} ") else {
            continue;
        };
        let service = labels
            .split(',')
            .find_map(|l| l.strip_prefix("service=\""))
            .and_then(|v| v.strip_suffix('"'));
        if let (Some(service), Ok(value)) = (service, value.trim().parse::<f64>()) {
            *totals.entry(service.to_string()).or_insert(0.0) += value;
        }
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_requests_per_service() {
        let metrics = r#"
# HELP traefik_service_requests_total How many HTTP requests processed on a service.
# TYPE traefik_service_requests_total counter
traefik_service_requests_total{code="200",method="GET",protocol="http",service="team-a-web-http@kubernetes"} 7
traefik_service_requests_total{code="404",method="GET",protocol="http",service="team-a-web-http@kubernetes"} 2
traefik_service_requests_total{code="200",method="POST",protocol="http",service="team-a-api-http@kubernetes"} 1e+00
traefik_entrypoint_requests_total{code="200",entrypoint="web",method="GET",protocol="http"} 10
"#;
        let totals = requests_by_service(metrics);
        assert_eq!(totals[&traefik_service("team-a", "web")], 9.0);
        assert_eq!(totals[&traefik_service("team-a", "api")], 1.0);
        assert_eq!(totals.len(), 2);
    }
}
