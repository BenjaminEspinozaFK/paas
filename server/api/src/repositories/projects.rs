use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::domain::{Project, QuotaOverride};

const COLUMNS: &str = "id, slug, name, namespace, created_at, expires_at, quota_cpu, quota_memory, quota_storage, quota_pods";

pub async fn list(db: &PgPool, org_id: Uuid) -> sqlx::Result<Vec<Project>> {
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM projects WHERE org_id = $1 ORDER BY name"
    ))
    .bind(org_id)
    .fetch_all(db)
    .await
}

pub async fn find(db: &PgPool, org_id: Uuid, slug: &str) -> sqlx::Result<Option<Project>> {
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM projects WHERE org_id = $1 AND slug = $2"
    ))
    .bind(org_id)
    .bind(slug)
    .fetch_optional(db)
    .await
}

pub async fn insert(
    db: impl PgExecutor<'_>,
    org_id: Uuid,
    slug: &str,
    name: &str,
    namespace: &str,
) -> sqlx::Result<Project> {
    sqlx::query_as(&format!(
        "INSERT INTO projects (org_id, slug, name, namespace) VALUES ($1, $2, $3, $4) RETURNING {COLUMNS}"
    ))
    .bind(org_id)
    .bind(slug)
    .bind(name)
    .bind(namespace)
    .fetch_one(db)
    .await
}

pub async fn delete(db: &PgPool, id: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM projects WHERE id = $1")
        .bind(id)
        .execute(db)
        .await
        .map(|_| ())
}

/// Todos los proyectos (para aplicar políticas al arrancar).
pub async fn list_all(db: &PgPool) -> sqlx::Result<Vec<Project>> {
    sqlx::query_as(&format!("SELECT {COLUMNS} FROM projects"))
        .fetch_all(db)
        .await
}

pub async fn set_quota(db: &PgPool, id: Uuid, quota: &QuotaOverride) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE projects SET quota_cpu = $2, quota_memory = $3, quota_storage = $4, quota_pods = $5 WHERE id = $1",
    )
    .bind(id)
    .bind(&quota.quota_cpu)
    .bind(&quota.quota_memory)
    .bind(&quota.quota_storage)
    .bind(quota.quota_pods)
    .execute(db)
    .await
    .map(|_| ())
}

pub async fn set_expiration(
    db: &PgPool,
    id: Uuid,
    expires_at: Option<time::OffsetDateTime>,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE projects SET expires_at = $2 WHERE id = $1")
        .bind(id)
        .bind(expires_at)
        .execute(db)
        .await
        .map(|_| ())
}

/// Namespace de cada proyecto y si está vencido (por su fecha o la de su organización).
pub async fn expiry_states(db: &PgPool) -> sqlx::Result<Vec<(String, bool)>> {
    sqlx::query_as(
        "SELECT p.namespace,
                COALESCE(LEAST(p.expires_at, o.expires_at) <= now(), false) AS expired
         FROM projects p JOIN organizations o ON o.id = p.org_id",
    )
    .fetch_all(db)
    .await
}
