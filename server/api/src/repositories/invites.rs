//! Invitaciones por link.

use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::domain::{Invite, InvitePreview, Role};

pub async fn insert(
    db: &PgPool,
    token_hash: &[u8],
    org_id: Uuid,
    role: Role,
    created_by: Uuid,
    max_uses: Option<i32>,
    expires_at: OffsetDateTime,
) -> sqlx::Result<Invite> {
    sqlx::query_as(
        "INSERT INTO invites (token_hash, org_id, role, created_by, max_uses, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, role, max_uses, uses, expires_at, created_at",
    )
    .bind(token_hash)
    .bind(org_id)
    .bind(role.as_str())
    .bind(created_by)
    .bind(max_uses)
    .bind(expires_at)
    .fetch_one(db)
    .await
}

/// Invitaciones todavía utilizables de una organización.
pub async fn list_active(db: &PgPool, org_id: Uuid) -> sqlx::Result<Vec<Invite>> {
    sqlx::query_as(
        "SELECT id, role, max_uses, uses, expires_at, created_at FROM invites
         WHERE org_id = $1 AND revoked_at IS NULL AND expires_at > now()
           AND (max_uses IS NULL OR uses < max_uses)
         ORDER BY created_at DESC",
    )
    .bind(org_id)
    .fetch_all(db)
    .await
}

pub async fn revoke(db: &PgPool, org_id: Uuid, id: Uuid) -> sqlx::Result<bool> {
    sqlx::query("UPDATE invites SET revoked_at = now() WHERE id = $1 AND org_id = $2 AND revoked_at IS NULL")
        .bind(id)
        .bind(org_id)
        .execute(db)
        .await
        .map(|r| r.rows_affected() > 0)
}

/// Organización y rol de una invitación utilizable (para mostrarla antes de aceptar).
pub async fn preview(db: &PgPool, token_hash: &[u8]) -> sqlx::Result<Option<InvitePreview>> {
    sqlx::query_as(
        "SELECT o.slug AS org_slug, o.name AS org_name, i.role, i.expires_at
         FROM invites i JOIN organizations o ON o.id = i.org_id
         WHERE i.token_hash = $1 AND i.revoked_at IS NULL AND i.expires_at > now()
           AND (i.max_uses IS NULL OR i.uses < i.max_uses)",
    )
    .bind(token_hash)
    .fetch_optional(db)
    .await
}

/// Consume un uso de la invitación (de forma atómica: dos personas no pueden
/// gastar el último uso a la vez). Devuelve la organización y el rol.
pub async fn consume(
    db: impl PgExecutor<'_>,
    token_hash: &[u8],
) -> sqlx::Result<Option<(Uuid, String, String)>> {
    sqlx::query_as(
        "UPDATE invites i SET uses = uses + 1
         FROM organizations o
         WHERE i.token_hash = $1 AND o.id = i.org_id
           AND i.revoked_at IS NULL AND i.expires_at > now()
           AND (i.max_uses IS NULL OR i.uses < i.max_uses)
         RETURNING i.org_id, i.role, o.slug",
    )
    .bind(token_hash)
    .fetch_optional(db)
    .await
}
