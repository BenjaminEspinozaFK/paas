use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum_extra::extract::cookie::CookieJar;
use serde::Serialize;
use uuid::Uuid;

use super::auth::with_cookie;
use super::extract::ClientIp;
use crate::domain::{CreatedInvite, Invite, InvitePreview, User};
use crate::error::{AppError, AppResult};
use crate::services::invites::{self, CreateInvite, Register};
use crate::state::AppState;

/// Respuesta al unirse: a qué organización ir.
#[derive(Serialize)]
pub struct Joined {
    org: String,
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
    Json(input): Json<CreateInvite>,
) -> AppResult<(StatusCode, Json<CreatedInvite>)> {
    let invite = invites::create(&state, &user, &org, input).await?;
    Ok((StatusCode::CREATED, Json(invite)))
}

pub async fn list(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
) -> AppResult<Json<Vec<Invite>>> {
    Ok(Json(invites::list(&state, &user, &org).await?))
}

pub async fn revoke(
    State(state): State<AppState>,
    user: User,
    Path((org, id)): Path<(String, Uuid)>,
) -> AppResult<StatusCode> {
    invites::revoke(&state, &user, &org, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Público: no requiere sesión (el token es la credencial).
pub async fn preview(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> AppResult<Json<InvitePreview>> {
    Ok(Json(invites::preview(&state, &token).await?))
}

pub async fn accept(
    State(state): State<AppState>,
    user: User,
    Path(token): Path<String>,
) -> AppResult<Json<Joined>> {
    let org = invites::accept(&state, &user, &token).await?;
    Ok(Json(Joined { org }))
}

/// Crear cuenta con la invitación (y quedar con la sesión iniciada).
pub async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    jar: CookieJar,
    Path(token): Path<String>,
    Json(input): Json<Register>,
) -> AppResult<(CookieJar, Json<Joined>)> {
    state
        .limits
        .check_signup(&ip)
        .map_err(AppError::TooManyRequests)?;
    let (session, org) = invites::register(&state, &token, input)
        .await
        .inspect_err(|_| state.limits.signup_failed(&ip))?;
    let (jar, _) = with_cookie(&state, jar, session);
    Ok((jar, Json(Joined { org })))
}
