use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;

use crate::domain::{DatabaseCredentials, DatabaseView, User};
use crate::error::AppResult;
use crate::services::databases::{self, CreateDatabase};
use crate::state::AppState;

type ProjectPath = Path<(String, String)>;
type DatabasePath = Path<(String, String, String)>;

pub async fn list(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): ProjectPath,
) -> AppResult<Json<Vec<DatabaseView>>> {
    Ok(Json(databases::list(&state, &user, &org, &project).await?))
}

pub async fn create(
    State(state): State<AppState>,
    user: User,
    Path((org, project)): ProjectPath,
    Json(input): Json<CreateDatabase>,
) -> AppResult<(StatusCode, Json<DatabaseView>)> {
    let db = databases::create(&state, &user, &org, &project, input).await?;
    Ok((StatusCode::CREATED, Json(db)))
}

pub async fn delete(
    State(state): State<AppState>,
    user: User,
    Path((org, project, db)): DatabasePath,
) -> AppResult<StatusCode> {
    databases::delete(&state, &user, &org, &project, &db).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn credentials(
    State(state): State<AppState>,
    user: User,
    Path((org, project, db)): DatabasePath,
) -> AppResult<Json<DatabaseCredentials>> {
    Ok(Json(
        databases::credentials(&state, &user, &org, &project, &db).await?,
    ))
}
