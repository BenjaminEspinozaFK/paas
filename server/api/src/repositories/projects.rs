use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::domain::Project;

const COLUMNS: &str = "id, slug, name, namespace, created_at";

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
