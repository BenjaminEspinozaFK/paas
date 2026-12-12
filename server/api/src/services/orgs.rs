//! Organizaciones y miembros.
//!
//! Un administrador de la plataforma (`is_admin`) actúa como owner en todas.

use serde::Deserialize;
use uuid::Uuid;

use crate::domain::{Member, OrgAccess, OrgSummary, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::repositories::{orgs, users};
use crate::state::AppState;

/// Carga la organización y verifica que el usuario tenga al menos rol `min`.
/// Si no es miembro responde 404: no revelamos que la organización existe.
pub async fn access(state: &AppState, user: &User, slug: &str, min: Role) -> AppResult<OrgAccess> {
    let org = orgs::find_with_role(&state.db, slug, user.id)
        .await?
        .ok_or(AppError::NotFound("organization"))?;

    let role = match (user.is_admin, org.role) {
        (true, _) => Role::Owner,
        (false, Some(role)) => role.parse()?,
        (false, None) => return Err(AppError::NotFound("organization")),
    };
    if role < min {
        return Err(AppError::Forbidden);
    }
    Ok(OrgAccess {
        id: org.id,
        slug: org.slug,
        name: org.name,
        role,
        expires_at: org.expires_at,
    })
}

pub async fn list(state: &AppState, user: &User) -> AppResult<Vec<OrgSummary>> {
    Ok(orgs::list_for_user(&state.db, user.id, user.is_admin).await?)
}

#[derive(Deserialize)]
pub struct CreateOrg {
    pub slug: String,
    pub name: String,
}

/// Crea la organización; quien la crea queda como owner.
pub async fn create(state: &AppState, user: &User, input: CreateOrg) -> AppResult<OrgAccess> {
    validate::slug("slug", &input.slug, 30)?;
    validate::display_name("name", &input.name)?;
    let name = input.name.trim().to_string();

    let mut tx = state.db.begin().await?;
    let id = orgs::insert(&mut *tx, &input.slug, &name)
        .await
        .map_err(|e| AppError::from(e).conflict_as("organization slug already taken"))?;
    orgs::upsert_member(&mut *tx, id, user.id, Role::Owner).await?;
    tx.commit().await?;

    Ok(OrgAccess {
        id,
        slug: input.slug,
        name,
        role: Role::Owner,
        expires_at: None,
    })
}

// ---------- Miembros ----------

pub async fn members(state: &AppState, user: &User, slug: &str) -> AppResult<Vec<Member>> {
    let org = access(state, user, slug, Role::Viewer).await?;
    Ok(orgs::list_members(&state.db, org.id).await?)
}

async fn role_of(state: &AppState, org_id: Uuid, user_id: Uuid) -> AppResult<Option<Role>> {
    orgs::member_role(&state.db, org_id, user_id)
        .await?
        .map(|r| r.parse())
        .transpose()
}

/// Error si `org_id` quedaría sin owners.
async fn ensure_other_owner(state: &AppState, org_id: Uuid) -> AppResult<()> {
    if orgs::owner_count(&state.db, org_id).await? <= 1 {
        return Err(AppError::Conflict(
            "an organization needs at least one owner".into(),
        ));
    }
    Ok(())
}

#[derive(Deserialize)]
pub struct SetMember {
    pub email: String,
    pub role: Role,
}

/// Agrega un usuario existente a la organización, o cambia su rol.
pub async fn set_member(
    state: &AppState,
    user: &User,
    slug: &str,
    input: SetMember,
) -> AppResult<()> {
    let org = access(state, user, slug, Role::Admin).await?;
    let target = users::find_id_by_email(&state.db, &input.email.trim().to_lowercase())
        .await?
        .ok_or(AppError::NotFound("user"))?;

    let previous = role_of(state, org.id, target).await?;
    // Solo un owner puede crear owners o modificar a otro owner.
    let touches_owner = input.role == Role::Owner || previous == Some(Role::Owner);
    if touches_owner && org.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    if previous == Some(Role::Owner) && input.role != Role::Owner {
        ensure_other_owner(state, org.id).await?;
    }
    Ok(orgs::upsert_member(&state.db, org.id, target, input.role).await?)
}

pub async fn remove_member(
    state: &AppState,
    user: &User,
    slug: &str,
    member_id: Uuid,
) -> AppResult<()> {
    let org = access(state, user, slug, Role::Admin).await?;
    let role = role_of(state, org.id, member_id)
        .await?
        .ok_or(AppError::NotFound("member"))?;
    if role == Role::Owner {
        if org.role != Role::Owner {
            return Err(AppError::Forbidden);
        }
        ensure_other_owner(state, org.id).await?;
    }
    Ok(orgs::delete_member(&state.db, org.id, member_id).await?)
}
