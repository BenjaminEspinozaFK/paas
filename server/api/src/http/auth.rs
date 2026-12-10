//! Login, logout y configuración inicial.
//!
//! La cookie es `HttpOnly` y `SameSite=Lax`, y no lleva `Domain`, así que las
//! apps desplegadas en subdominios nunca la reciben.

use axum::Json;
use axum::extract::State;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};

use super::extract::SESSION_COOKIE;
use crate::domain::{AuthStatus, User};
use crate::error::AppResult;
use crate::services::auth::{self, LoginInput, Session, SetupInput};
use crate::state::AppState;

pub(crate) fn session_cookie(state: &AppState, token: String) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .secure(state.config.secure_cookies)
        .max_age(time::Duration::hours(state.config.session_hours))
        .build()
}

pub(crate) fn with_cookie(
    state: &AppState,
    jar: CookieJar,
    session: Session,
) -> (CookieJar, Json<User>) {
    (
        jar.add(session_cookie(state, session.token)),
        Json(session.user),
    )
}

/// Estado de la sesión, sin exigir login: la UI lo usa para decidir qué mostrar.
pub async fn status(
    State(state): State<AppState>,
    user: Option<User>,
) -> AppResult<Json<AuthStatus>> {
    Ok(Json(auth::status(&state, user).await?))
}

pub async fn setup(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(input): Json<SetupInput>,
) -> AppResult<(CookieJar, Json<User>)> {
    let session = auth::setup(&state, input).await?;
    Ok(with_cookie(&state, jar, session))
}

pub async fn login(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(input): Json<LoginInput>,
) -> AppResult<(CookieJar, Json<User>)> {
    let session = auth::login(&state, input).await?;
    Ok(with_cookie(&state, jar, session))
}

pub async fn logout(State(state): State<AppState>, jar: CookieJar) -> AppResult<CookieJar> {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        auth::logout(&state, cookie.value()).await?;
    }
    Ok(jar.remove(Cookie::build(SESSION_COOKIE).path("/")))
}
