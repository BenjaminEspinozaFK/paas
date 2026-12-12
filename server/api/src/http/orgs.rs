use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use uuid::Uuid;

use crate::domain::{Member, OrgAccess, OrgSummary, Role, User};
use crate::error::AppResult;
use crate::services::expiration::{self, SetExpiration};
use crate::services::orgs::{self, CreateOrg, SetMember};
use crate::state::AppState;

pub async fn list(State(state): State<AppState>, user: User) -> AppResult<Json<Vec<OrgSummary>>> {
    Ok(Json(orgs::list(&state, &user).await?))
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Json(input): Json<CreateOrg>,
) -> AppResult<(StatusCode, Json<OrgAccess>)> {
    let org = orgs::create(&state, &user, input).await?;
    Ok((StatusCode::CREATED, Json(org)))
}

pub async fn get(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
) -> AppResult<Json<OrgAccess>> {
    Ok(Json(orgs::access(&state, &user, &org, Role::Viewer).await?))
}

pub async fn members(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
) -> AppResult<Json<Vec<Member>>> {
    Ok(Json(orgs::members(&state, &user, &org).await?))
}

pub async fn set_member(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
    Json(input): Json<SetMember>,
) -> AppResult<StatusCode> {
    orgs::set_member(&state, &user, &org, input).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove_member(
    State(state): State<AppState>,
    user: User,
    Path((org, member_id)): Path<(String, Uuid)>,
) -> AppResult<StatusCode> {
    orgs::remove_member(&state, &user, &org, member_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn set_expiration(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
    Json(input): Json<SetExpiration>,
) -> AppResult<Json<OrgAccess>> {
    Ok(Json(expiration::set_org(&state, &user, &org, input).await?))
}
