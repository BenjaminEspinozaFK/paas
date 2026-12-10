//! Invitaciones por link: un admin crea un link con rol y vencimiento; quien
//! lo abre se une a la organización (creando su cuenta si no tiene).
//!
//! No hay registro abierto: una cuenta nueva solo se crea con una invitación
//! válida (o con OIDC, ver `services::oidc`).

use serde::Deserialize;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::domain::{CreatedInvite, Invite, InvitePreview, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::repositories::{invites, orgs, users};
use crate::services::auth::{self, Session, hash_password, hash_token, new_token};
use crate::services::orgs::access;
use crate::state::AppState;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateInvite {
    pub role: Role,
    /// Días de validez (1 a 30).
    #[serde(default = "default_days")]
    pub expires_in_days: i64,
    /// Usos máximos; `None` = sin límite.
    #[serde(default)]
    pub max_uses: Option<i32>,
}

fn default_days() -> i64 {
    7
}

pub async fn create(
    state: &AppState,
    user: &User,
    org: &str,
    input: CreateInvite,
) -> AppResult<CreatedInvite> {
    let org = access(state, user, org, Role::Admin).await?;
    // Igual que al agregar miembros: solo un owner invita owners.
    if input.role == Role::Owner && org.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    if !(1..=30).contains(&input.expires_in_days) {
        return Err(AppError::validation(
            "expiresInDays",
            "must be between 1 and 30 days",
        ));
    }
    if input.max_uses.is_some_and(|n| !(1..=1000).contains(&n)) {
        return Err(AppError::validation(
            "maxUses",
            "must be between 1 and 1000",
        ));
    }
    let token = new_token();
    let invite = invites::insert(
        &state.db,
        &hash_token(&token),
        org.id,
        input.role,
        user.id,
        input.max_uses,
        OffsetDateTime::now_utc() + Duration::days(input.expires_in_days),
    )
    .await?;
    Ok(CreatedInvite { invite, token })
}

pub async fn list(state: &AppState, user: &User, org: &str) -> AppResult<Vec<Invite>> {
    let org = access(state, user, org, Role::Admin).await?;
    Ok(invites::list_active(&state.db, org.id).await?)
}

pub async fn revoke(state: &AppState, user: &User, org: &str, id: Uuid) -> AppResult<()> {
    let org = access(state, user, org, Role::Admin).await?;
    if invites::revoke(&state.db, org.id, id).await? {
        Ok(())
    } else {
        Err(AppError::NotFound("invite"))
    }
}

/// A qué organización invita un link (público: basta con tener el token).
pub async fn preview(state: &AppState, token: &str) -> AppResult<InvitePreview> {
    invites::preview(&state.db, &hash_token(token))
        .await?
        .ok_or(AppError::NotFound("invite"))
}

/// Une a `user` a la organización de la invitación. Devuelve el slug.
pub async fn accept(state: &AppState, user: &User, token: &str) -> AppResult<String> {
    let mut tx = state.db.begin().await?;
    let (org_id, role, slug) = invites::consume(&mut *tx, &hash_token(token))
        .await?
        .ok_or(AppError::NotFound("invite"))?;
    orgs::add_member_keep_highest(&mut *tx, org_id, user.id, role.parse()?).await?;
    tx.commit().await?;
    Ok(slug)
}

#[derive(Deserialize)]
pub struct Register {
    pub name: String,
    pub email: String,
    pub password: String,
}

/// Crea una cuenta con una invitación válida, la une a la organización e
/// inicia sesión. Todo o nada: si la invitación ya no sirve, no se crea nada.
pub async fn register(
    state: &AppState,
    token: &str,
    input: Register,
) -> AppResult<(Session, String)> {
    let email = input.email.trim().to_lowercase();
    validate::email(&email)?;
    validate::display_name("name", &input.name)?;
    validate::password(&input.password)?;
    let hash = hash_password(&input.password)?;

    let mut tx = state.db.begin().await?;
    let (org_id, role, slug) = invites::consume(&mut *tx, &hash_token(token))
        .await?
        .ok_or(AppError::NotFound("invite"))?;
    let created = users::insert(&mut *tx, &email, input.name.trim(), &hash, false)
        .await
        .map_err(|e| {
            AppError::from(e).conflict_as("this email already has an account: sign in to accept")
        })?;
    orgs::add_member_keep_highest(&mut *tx, org_id, created.id, role.parse()?).await?;
    tx.commit().await?;

    let user = User {
        id: created.id,
        email: created.email,
        name: created.name,
        is_admin: false,
    };
    Ok((auth::start_session(state, user).await?, slug))
}
