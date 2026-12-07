//! Gestión de usuarios (solo administradores de la plataforma).
//! Más adelante: invitaciones por link y login con OIDC.

use serde::Deserialize;

use crate::domain::{User, UserRecord, validate};
use crate::error::{AppError, AppResult};
use crate::repositories::users;
use crate::services::auth::hash_password;
use crate::state::AppState;

fn require_admin(actor: &User) -> AppResult<()> {
    if actor.is_admin {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

pub async fn list(state: &AppState, actor: &User) -> AppResult<Vec<UserRecord>> {
    require_admin(actor)?;
    Ok(users::list(&state.db).await?)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateUser {
    pub email: String,
    pub name: String,
    pub password: String,
    #[serde(default)]
    pub is_admin: bool,
}

pub async fn create(state: &AppState, actor: &User, input: CreateUser) -> AppResult<UserRecord> {
    require_admin(actor)?;
    let email = input.email.trim().to_lowercase();
    validate::email(&email)?;
    validate::display_name("name", &input.name)?;
    validate::password(&input.password)?;

    let hash = hash_password(&input.password)?;
    users::insert(&state.db, &email, input.name.trim(), &hash, input.is_admin)
        .await
        .map_err(|e| AppError::from(e).conflict_as("email already registered"))
}
