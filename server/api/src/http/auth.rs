//! Login, logout y configuración inicial.
//!
//! La cookie es `HttpOnly` y `SameSite=Lax`, y no lleva `Domain`, así que las
//! apps desplegadas en subdominios nunca la reciben.

use axum::Json;
use axum::extract::State;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};

use super::extract::{ClientIp, SESSION_COOKIE};
use crate::domain::{AuthStatus, User};
use crate::error::{AppError, AppResult};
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
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Json(input): Json<SetupInput>,
) -> AppResult<(CookieJar, Json<User>)> {
    state
        .limits
        .signup_ip
        .hit(&ip)
        .map_err(AppError::TooManyRequests)?;
    let session = auth::setup(&state, input).await?;
    Ok(with_cookie(&state, jar, session))
}

/// Login con límite de intentos: por IP (todos los intentos) y por correo
/// (solo los fallidos, para que nadie pruebe contraseñas de una cuenta desde
/// muchas IPs). Un login correcto borra los fallos de ese correo.
pub async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Json(input): Json<LoginInput>,
) -> AppResult<(CookieJar, Json<User>)> {
    let email_key = input.email.trim().to_lowercase();
    state
        .limits
        .login_ip
        .hit(&ip)
        .map_err(AppError::TooManyRequests)?;
    if let Some(wait) = state.limits.login_email.blocked(&email_key) {
        return Err(AppError::TooManyRequests(wait));
    }
    match auth::login(&state, input).await {
        Ok(session) => {
            state.limits.login_email.reset(&email_key);
            Ok(with_cookie(&state, jar, session))
        }
        Err(AppError::InvalidCredentials) => {
            state.limits.login_email.record(&email_key);
            Err(AppError::InvalidCredentials)
        }
        Err(e) => Err(e),
    }
}

pub async fn logout(State(state): State<AppState>, jar: CookieJar) -> AppResult<CookieJar> {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        auth::logout(&state, cookie.value()).await?;
    }
    Ok(jar.remove(Cookie::build(SESSION_COOKIE).path("/")))
}
