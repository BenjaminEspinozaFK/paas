//! Apps: CRUD en JSON y dos streams Server-Sent Events (estado y logs).

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures::{Stream, StreamExt, stream};
use serde::Serialize;

use crate::domain::{
    AppEvent, AppView, BuildEvent, BuildView, DatabaseEvent, DatabaseView, LogEvent, User,
};
use crate::error::AppResult;
use crate::services::apps::{self, CreateApp, UpdateApp};
use crate::services::{builds, databases};
use crate::state::AppState;

type ProjectPath = Path<(String, String)>;
type AppPath = Path<(String, String, String)>;

pub async fn list(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): ProjectPath,
) -> AppResult<Json<Vec<AppView>>> {
    Ok(Json(apps::list(&state, &user, &org, &project).await?))
}

pub async fn get(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<Json<AppView>> {
    Ok(Json(apps::get(&state, &user, &org, &project, &app).await?))
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): ProjectPath,
    Json(input): Json<CreateApp>,
) -> AppResult<(StatusCode, Json<AppView>)> {
    let app = apps::create(&state, &user, &org, &project, input).await?;
    Ok((StatusCode::CREATED, Json(app)))
}

pub async fn update(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
    Json(input): Json<UpdateApp>,
) -> AppResult<Json<AppView>> {
    Ok(Json(
        apps::update(&state, &user, &org, &project, &app, input).await?,
    ))
}

pub async fn delete(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<StatusCode> {
    apps::delete(&state, &user, &org, &project, &app).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Server-Sent Events ----------

/// Respuesta SSE con keep-alive (evita que proxies corten la conexión inactiva).
pub fn sse(events: impl Stream<Item = Event> + Send + 'static) -> Response {
    Sse::new(events.map(Ok::<_, Infallible>))
        .keep_alive(KeepAlive::default())
        .into_response()
}

/// Evento sin contenido. Lleva `data` igual, porque el navegador descarta
/// los eventos SSE con datos vacíos.
pub fn signal(name: &str) -> Event {
    Event::default().event(name).data("{}")
}

fn json_event(name: &str, data: &impl Serialize) -> Option<Event> {
    Event::default().event(name).json_data(data).ok()
}

/// Estado en vivo de las Apps y bases de datos del proyecto.
///
/// Apps: `reset` (empieza la lista), `app` (alta o cambio), `deleted` (baja),
/// `ready` (terminó la carga inicial).
/// Bases: `databases-reset`, `database`, `database-deleted`, `databases-ready`.
/// Builds: `build` (alta o cambio) y `build-deleted`.
pub async fn events(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): ProjectPath,
) -> AppResult<Response> {
    let app_events = apps::watch(&state, &user, &org, &project)
        .await?
        .filter_map(|event| async move {
            match event {
                AppEvent::Reset => Some(signal("reset")),
                AppEvent::Upsert(app) => json_event("app", &*app),
                AppEvent::Deleted(name) => Some(Event::default().event("deleted").data(name)),
                AppEvent::Ready => Some(signal("ready")),
            }
        });
    let database_events = databases::watch(&state, &user, &org, &project)
        .await?
        .filter_map(|event| async move {
            match event {
                DatabaseEvent::Reset => Some(signal("databases-reset")),
                DatabaseEvent::Upsert(db) => json_event("database", &DatabaseView::from(&*db)),
                DatabaseEvent::Deleted(name) => {
                    Some(Event::default().event("database-deleted").data(name))
                }
                DatabaseEvent::Ready => Some(signal("databases-ready")),
            }
        });
    let build_events = builds::watch(&state, &user, &org, &project)
        .await?
        .filter_map(|event| async move {
            match event {
                BuildEvent::Upsert(build) => json_event("build", &BuildView::from(&*build)),
                BuildEvent::Deleted(name) => {
                    Some(Event::default().event("build-deleted").data(name))
                }
            }
        });
    Ok(sse(stream::select(
        stream::select(app_events, database_events),
        build_events,
    )))
}

/// Logs en vivo de todas las réplicas de una App.
///
/// Eventos: `reset` (inicio), `log` ({pod, line}), `pod` ({pod, state:
/// "started" | "ended" | "previous"}) e `info` (no hay réplicas corriendo).
/// `previous` antecede las líneas del último intento de un contenedor caído.
pub async fn logs(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<Response> {
    let events = apps::logs(&state, &user, &org, &project, &app).await?;
    // `retry`: si la conexión se corta, el navegador reintenta a los 3 segundos.
    let header = stream::once(async { signal("reset").retry(Duration::from_secs(3)) });
    let body = events.filter_map(|event| async move {
        match event {
            LogEvent::Line { pod, line } => {
                json_event("log", &serde_json::json!({ "pod": pod, "line": line }))
            }
            LogEvent::PodStarted(pod) => json_event(
                "pod",
                &serde_json::json!({ "pod": pod, "state": "started" }),
            ),
            LogEvent::PreviousAttempt(pod) => json_event(
                "pod",
                &serde_json::json!({ "pod": pod, "state": "previous" }),
            ),
            LogEvent::PodEnded(pod) => {
                json_event("pod", &serde_json::json!({ "pod": pod, "state": "ended" }))
            }
            LogEvent::NoReplicas => {
                Some(Event::default().event("info").data("no running replicas"))
            }
        }
    });
    Ok(sse(header.chain(body)))
}

pub async fn restart(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<Json<AppView>> {
    Ok(Json(
        apps::restart(&state, &user, &org, &project, &app).await?,
    ))
}

pub async fn wake(
    State(state): State<AppState>,
    user: User,
    Path((org, project, app)): AppPath,
) -> AppResult<Json<AppView>> {
    Ok(Json(apps::wake(&state, &user, &org, &project, &app).await?))
}
