use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use crate::domain::{User, UserRecord};
use crate::error::AppResult;
use crate::services::users::{self, CreateUser};
use crate::state::AppState;

pub async fn list(State(state): State<AppState>, user: User) -> AppResult<Json<Vec<UserRecord>>> {
    Ok(Json(users::list(&state, &user).await?))
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Json(input): Json<CreateUser>,
) -> AppResult<(StatusCode, Json<UserRecord>)> {
    let created = users::create(&state, &user, input).await?;
    Ok((StatusCode::CREATED, Json(created)))
}
