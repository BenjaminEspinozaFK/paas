//! Página del despertador (puerto aparte: solo le llega tráfico de las apps).

use axum::extract::State;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};

use crate::services::waker::{self, Visit};
use crate::state::AppState;

/// Segundos entre recargas mientras la app despierta.
const RETRY_SECONDS: u32 = 3;

pub async fn visit(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or_default();
    let english = headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|l| l.trim_start().starts_with("en"));
    let visit = match waker::visit(&state, host).await {
        Ok(visit) => visit,
        Err(e) => {
            tracing::warn!(error = %e, "el despertador no pudo despertar la app");
            Visit::Waking
        }
    };
    let (status, title, text, retry) = match (visit, english) {
        (Visit::Waking, false) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Despertando la app…",
            "Estaba dormida porque nadie la visitó en un rato. Tarda unos segundos; esta página se recarga sola.",
            Some(RETRY_SECONDS),
        ),
        (Visit::Waking, true) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Waking the app up…",
            "It was asleep because nobody visited it for a while. It takes a few seconds; this page reloads by itself.",
            Some(RETRY_SECONDS),
        ),
        (Visit::Failing, false) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "La app no pudo iniciar",
            "Si es tuya, revisa su estado y sus logs en el panel.",
            Some(15),
        ),
        (Visit::Failing, true) => (
            StatusCode::SERVICE_UNAVAILABLE,
            "The app could not start",
            "If it is yours, check its status and logs in the dashboard.",
            Some(15),
        ),
        (Visit::Unknown, false) => (
            StatusCode::NOT_FOUND,
            "No encontrada",
            "Ninguna app usa este dominio.",
            None,
        ),
        (Visit::Unknown, true) => (
            StatusCode::NOT_FOUND,
            "Not found",
            "No app uses this domain.",
            None,
        ),
    };
    let refresh = retry.map_or_else(String::new, |s| {
        format!(r#"<meta http-equiv="refresh" content="{s}">"#)
    });
    let spinner = if retry.is_some() && status == StatusCode::SERVICE_UNAVAILABLE {
        r#"<div class="spin"></div>"#
    } else {
        ""
    };
    let page = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta name="color-scheme" content="light dark"><meta name="viewport" content="width=device-width,initial-scale=1">{refresh}<title>{title}</title>
<style>body{{margin:0;min-height:100vh;display:grid;place-items:center;font:15px/1.5 system-ui,sans-serif;background:#fafafa;color:#18181b}}
main{{max-width:28rem;padding:2rem;text-align:center}}h1{{font-size:1.25rem;margin:1rem 0 .5rem}}p{{color:#52525b;margin:0}}
.spin{{width:28px;height:28px;margin:auto;border:3px solid #e4e4e7;border-top-color:#6d4aff;border-radius:50%;animation:s 1s linear infinite}}
@keyframes s{{to{{transform:rotate(360deg)}}}}
@media (prefers-color-scheme:dark){{body{{background:#0e0e11;color:#f4f4f5}}p{{color:#a1a1aa}}.spin{{border-color:#27272a;border-top-color:#8b6cff}}}}</style></head>
<body><main>{spinner}<h1>{title}</h1><p>{text}</p></main></body></html>"#
    );
    let mut response = (status, Html(page)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(seconds) = retry {
        headers.insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    }
    response
}
