//! Organizaciones y membresías.

use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::domain::{Member, OrgSummary, Role};

#[derive(sqlx::FromRow)]
pub struct OrgWithRole {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    /// Rol del usuario consultado; `None` si no es miembro.
    pub role: Option<String>,
    pub expires_at: Option<time::OffsetDateTime>,
}

pub async fn find_with_role(
    db: &PgPool,
    slug: &str,
    user_id: Uuid,
) -> sqlx::Result<Option<OrgWithRole>> {
    sqlx::query_as(
        "SELECT o.id, o.slug, o.name, m.role, o.expires_at
         FROM organizations o
         LEFT JOIN memberships m ON m.org_id = o.id AND m.user_id = $2
         WHERE o.slug = $1",
    )
    .bind(slug)
    .bind(user_id)
    .fetch_optional(db)
    .await
}

/// Organizaciones del usuario (todas si `include_all`).
pub async fn list_for_user(
    db: &PgPool,
    user_id: Uuid,
    include_all: bool,
) -> sqlx::Result<Vec<OrgSummary>> {
    sqlx::query_as(
        "SELECT o.slug, o.name,
                COALESCE(m.role, 'owner') AS role,
                (SELECT count(*) FROM projects p WHERE p.org_id = o.id) AS project_count
         FROM organizations o
         LEFT JOIN memberships m ON m.org_id = o.id AND m.user_id = $1
         WHERE m.user_id IS NOT NULL OR $2
         ORDER BY o.name",
    )
    .bind(user_id)
    .bind(include_all)
    .fetch_all(db)
    .await
}

pub async fn insert(db: impl PgExecutor<'_>, slug: &str, name: &str) -> sqlx::Result<Uuid> {
    sqlx::query_scalar("INSERT INTO organizations (slug, name) VALUES ($1, $2) RETURNING id")
        .bind(slug)
        .bind(name)
        .fetch_one(db)
        .await
}

// ---------- Membresías ----------

pub async fn list_members(db: &PgPool, org_id: Uuid) -> sqlx::Result<Vec<Member>> {
    sqlx::query_as(
        "SELECT u.id AS user_id, u.email, u.name, m.role
         FROM memberships m JOIN users u ON u.id = m.user_id
         WHERE m.org_id = $1
         ORDER BY u.name",
    )
    .bind(org_id)
    .fetch_all(db)
    .await
}

pub async fn member_role(db: &PgPool, org_id: Uuid, user_id: Uuid) -> sqlx::Result<Option<String>> {
    sqlx::query_scalar("SELECT role FROM memberships WHERE org_id = $1 AND user_id = $2")
        .bind(org_id)
        .bind(user_id)
        .fetch_optional(db)
        .await
}

pub async fn owner_count(db: &PgPool, org_id: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM memberships WHERE org_id = $1 AND role = 'owner'")
        .bind(org_id)
        .fetch_one(db)
        .await
}

/// Agrega la membresía o cambia su rol si ya existe.
pub async fn upsert_member(
    db: impl PgExecutor<'_>,
    org_id: Uuid,
    user_id: Uuid,
    role: Role,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO memberships (org_id, user_id, role) VALUES ($1, $2, $3)
         ON CONFLICT (org_id, user_id) DO UPDATE SET role = EXCLUDED.role",
    )
    .bind(org_id)
    .bind(user_id)
    .bind(role.as_str())
    .execute(db)
    .await
    .map(|_| ())
}

pub async fn delete_member(db: &PgPool, org_id: Uuid, user_id: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM memberships WHERE org_id = $1 AND user_id = $2")
        .bind(org_id)
        .bind(user_id)
        .execute(db)
        .await
        .map(|_| ())
}

/// Agrega la membresía; si ya era miembro, se queda con el rol más alto.
pub async fn add_member_keep_highest(
    db: impl PgExecutor<'_>,
    org_id: Uuid,
    user_id: Uuid,
    role: Role,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO memberships (org_id, user_id, role) VALUES ($1, $2, $3)
         ON CONFLICT (org_id, user_id) DO UPDATE SET role =
           CASE WHEN array_position(ARRAY['viewer','developer','admin','owner'], EXCLUDED.role)
                   > array_position(ARRAY['viewer','developer','admin','owner'], memberships.role)
                THEN EXCLUDED.role ELSE memberships.role END",
    )
    .bind(org_id)
    .bind(user_id)
    .bind(role.as_str())
    .execute(db)
    .await
    .map(|_| ())
}

pub async fn set_expiration(
    db: &PgPool,
    org_id: Uuid,
    expires_at: Option<time::OffsetDateTime>,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE organizations SET expires_at = $2 WHERE id = $1")
        .bind(org_id)
        .bind(expires_at)
        .execute(db)
        .await
        .map(|_| ())
}
