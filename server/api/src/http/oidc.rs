//! Login con OIDC: dos redirecciones del navegador (ida al proveedor y vuelta).
//! Los errores no se muestran como JSON: se vuelve a /login con un código.

use axum::extract::{Query, State};
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::Deserialize;
use tracing::warn;

use super::auth::session_cookie;
use crate::error::AppError;
use crate::services::oidc;
use crate::state::AppState;

const STATE_COOKIE: &str = "paas_oidc";
const COOKIE_PATH: &str = "/api/v1/auth/oidc";

fn back_to_login(code: &str) -> Response {
    Redirect::to(&format!("/login?error={code}")).into_response()
}

#[derive(Deserialize)]
pub struct LoginQuery {
    invite: Option<String>,
    next: Option<String>,
}

pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Query(q): Query<LoginQuery>,
) -> Response {
    let Some(client) = state.oidc.clone() else {
        return AppError::NotFound("route").into_response();
    };
    match oidc::start(&state, &client, q.invite, q.next).await {
        Ok((url, login_state)) => {
            // El `state` queda atado a este navegador durante 10 minutos.
            let cookie = Cookie::build((STATE_COOKIE, login_state))
                .path(COOKIE_PATH)
                .http_only(true)
                .same_site(SameSite::Lax)
                .secure(state.config.secure_cookies)
                .max_age(time::Duration::minutes(10))
                .build();
            (jar.add(cookie), Redirect::to(&url)).into_response()
        }
        Err(e) => {
            warn!(error = %e, "no se pudo iniciar el login OIDC");
            back_to_login("oidc")
        }
    }
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

pub async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let Some(client) = state.oidc.clone() else {
        return AppError::NotFound("route").into_response();
    };
    let cookie_state = jar.get(STATE_COOKIE).map(|c| c.value().to_string());
    let jar = jar.remove(Cookie::build(STATE_COOKIE).path(COOKIE_PATH));
    let (Some(code), Some(login_state)) = (q.code, q.state) else {
        // El usuario canceló en el proveedor, o el proveedor devolvió un error.
        warn!(error = ?q.error, "login OIDC cancelado o rechazado");
        return (jar, back_to_login("oidc_cancelled")).into_response();
    };
    match oidc::finish(
        &state,
        &client,
        &code,
        &login_state,
        cookie_state.as_deref(),
    )
    .await
    {
        Ok(done) => {
            let jar = jar.add(session_cookie(&state, done.session.token));
            (jar, Redirect::to(&done.redirect)).into_response()
        }
        // Sin cuenta, sin invitación y con un dominio no permitido.
        Err(AppError::Forbidden) => (jar, back_to_login("oidc_no_account")).into_response(),
        Err(e) => {
            warn!(error = %e, "login OIDC fallido");
            (jar, back_to_login("oidc")).into_response()
        }
    }
}
