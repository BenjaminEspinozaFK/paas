use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::domain::{User, UserRecord};

pub async fn any_exists(db: impl PgExecutor<'_>) -> sqlx::Result<bool> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users)")
        .fetch_one(db)
        .await
}

/// Bloquea la tabla hasta el fin de la transacción (evita dos "primeros" admins).
pub async fn lock_table(db: impl PgExecutor<'_>) -> sqlx::Result<()> {
    sqlx::query("LOCK TABLE users IN EXCLUSIVE MODE")
        .execute(db)
        .await
        .map(|_| ())
}

pub async fn insert(
    db: impl PgExecutor<'_>,
    email: &str,
    name: &str,
    password_hash: &str,
    is_admin: bool,
) -> sqlx::Result<UserRecord> {
    sqlx::query_as(
        "INSERT INTO users (email, name, password_hash, is_admin) VALUES ($1, $2, $3, $4)
         RETURNING id, email, name, is_admin, created_at",
    )
    .bind(email)
    .bind(name)
    .bind(password_hash)
    .bind(is_admin)
    .fetch_one(db)
    .await
}

#[derive(sqlx::FromRow)]
pub struct UserWithHash {
    #[sqlx(flatten)]
    pub user: User,
    pub password_hash: String,
}

pub async fn find_with_hash(db: &PgPool, email: &str) -> sqlx::Result<Option<UserWithHash>> {
    sqlx::query_as("SELECT id, email, name, is_admin, password_hash FROM users WHERE email = $1")
        .bind(email)
        .fetch_optional(db)
        .await
}

/// Cuenta unida a una identidad OIDC.
pub async fn find_by_oidc_subject(db: &PgPool, subject: &str) -> sqlx::Result<Option<User>> {
    sqlx::query_as("SELECT id, email, name, is_admin FROM users WHERE oidc_subject = $1")
        .bind(subject)
        .fetch_optional(db)
        .await
}

/// Cuenta con este correo y la identidad OIDC a la que ya está unida, si hay.
pub async fn find_for_oidc(
    db: &PgPool,
    email: &str,
) -> sqlx::Result<Option<(User, Option<String>)>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        #[sqlx(flatten)]
        user: User,
        oidc_subject: Option<String>,
    }
    sqlx::query_as::<_, Row>(
        "SELECT id, email, name, is_admin, oidc_subject FROM users WHERE email = $1",
    )
    .bind(email)
    .fetch_optional(db)
    .await
    .map(|row| row.map(|r| (r.user, r.oidc_subject)))
}

pub async fn set_oidc_subject(
    db: impl PgExecutor<'_>,
    id: Uuid,
    subject: &str,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE users SET oidc_subject = $2 WHERE id = $1")
        .bind(id)
        .bind(subject)
        .execute(db)
        .await
        .map(|_| ())
}

pub async fn find_id_by_email(db: &PgPool, email: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT id FROM users WHERE email = $1")
        .bind(email)
        .fetch_optional(db)
        .await
}

pub async fn list(db: &PgPool) -> sqlx::Result<Vec<UserRecord>> {
    sqlx::query_as("SELECT id, email, name, is_admin, created_at FROM users ORDER BY name")
        .fetch_all(db)
        .await
}
