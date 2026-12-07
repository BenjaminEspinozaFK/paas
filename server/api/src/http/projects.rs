use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;

use crate::domain::{Project, User};
use crate::error::AppResult;
use crate::services::projects::{self, CreateProject};
use crate::state::AppState;

pub async fn list(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
) -> AppResult<Json<Vec<Project>>> {
    Ok(Json(projects::list(&state, &user, &org).await?))
}

pub async fn get(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): Path<(String, String)>,
) -> AppResult<Json<Project>> {
    Ok(Json(projects::get(&state, &user, &org, &project).await?))
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Path(org): Path<String>,
    Json(input): Json<CreateProject>,
) -> AppResult<(StatusCode, Json<Project>)> {
    let project = projects::create(&state, &user, &org, input).await?;
    Ok((StatusCode::CREATED, Json(project)))
}

pub async fn delete(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    projects::delete(&state, &user, &org, &project).await?;
    Ok(StatusCode::NO_CONTENT)
}
