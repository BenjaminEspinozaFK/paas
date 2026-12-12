//! Despertador: atiende las visitas a las apps dormidas.
//!
//! Mientras una App con autoSleep no tiene réplicas listas, el operator apunta
//! su Ingress aquí (ver `operator/src/sleep.rs`). Cada visita la despierta,
//! junto con las apps a las que envían sus rutas, y el visitante ve una página
//! que se recarga sola hasta que la App responde.

use kube::ResourceExt;
use paas_core::{App, AppPhase, SLEEPING_ANNOTATION};

use crate::cluster;
use crate::error::AppResult;
use crate::state::AppState;

pub enum Visit {
    /// Despertando (o arrancando): reintentar en unos segundos.
    Waking,
    /// Despierta pero con problemas: avisar en vez de esperar para siempre.
    Failing,
    /// Ninguna app usa ese dominio.
    Unknown,
}

/// Dominio de la URL pública de una App, sin esquema ni puerto.
fn host_of(app: &App) -> Option<&str> {
    let url = app.status.as_ref()?.url.as_deref()?;
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':']).next()
}

/// Despierta la App de `host` (y los destinos de sus rutas).
pub async fn visit(state: &AppState, host: &str) -> AppResult<Visit> {
    let host = host.split(':').next().unwrap_or_default();
    let apps = cluster::apps::list_all(&state.kube).await?;
    let Some(app) = apps
        .iter()
        .find(|a| host_of(a).is_some_and(|h| h.eq_ignore_ascii_case(host)))
    else {
        return Ok(Visit::Unknown);
    };
    let namespace = app.namespace().unwrap_or_default();
    let targets = apps.iter().filter(|other| {
        other.namespace().as_deref() == Some(namespace.as_str())
            && (other.name_any() == app.name_any()
                || app.spec.routes.iter().any(|r| r.app == other.name_any()))
    });
    for target in targets {
        if target.annotations().contains_key(SLEEPING_ANNOTATION) {
            cluster::apps::annotate(
                &state.kube,
                &namespace,
                &target.name_any(),
                SLEEPING_ANNOTATION,
                None,
            )
            .await?;
            tracing::info!(app = %target.name_any(), %namespace, "app despertada por una visita");
        }
    }
    let failing = app.status.as_ref().and_then(|s| s.phase) == Some(AppPhase::Failed)
        && !app.annotations().contains_key(SLEEPING_ANNOTATION);
    Ok(if failing {
        Visit::Failing
    } else {
        Visit::Waking
    })
}
