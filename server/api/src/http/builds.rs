//! Builds: historial, "Desplegar ahora", logs (SSE) y webhook de GitHub.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use axum::response::sse::Event;
use futures::{StreamExt, stream};
use serde_json::json;

use super::apps::{signal, sse};
use crate::cluster::builds::BuildLog;
use crate::domain::{BuildView, User};
use crate::error::AppResult;
use crate::services::builds;
use crate::state::AppState;

type AppPath = Path<(String, String, String)>;
type BuildPath = Path<(String, String, String, String)>;

pub async fn list(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<Json<Vec<BuildView>>> {
    Ok(Json(
        builds::list(&state, &user, &org, &project, &app).await?,
    ))
}

pub async fn deploy(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<(StatusCode, Json<BuildView>)> {
    let build = builds::deploy(&state, &user, &org, &project, &app).await?;
    Ok((StatusCode::CREATED, Json(build)))
}

/// Logs de un build. Eventos: `log` (línea), `unavailable` (el log ya no
/// existe) y `end` (terminó: el navegador debe cerrar la conexión).
pub async fn logs(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app, build)): BuildPath,
) -> AppResult<Response> {
    let lines = builds::logs(&state, &user, &org, &project, &app, &build).await?;
    let events = lines.map(|log| match log {
        BuildLog::Line(line) => Event::default().event("log").data(line),
        BuildLog::Unavailable => signal("unavailable"),
    });
    Ok(sse(events.chain(stream::once(async { signal("end") }))))
}

/// Webhook de GitHub (autenticado por firma, no por sesión).
pub async fn github_webhook(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let outcome = builds::github_webhook(
        &state,
        header("x-github-event"),
        header("x-hub-signature-256"),
        &body,
    )
    .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "builds": outcome.builds })),
    ))
}
