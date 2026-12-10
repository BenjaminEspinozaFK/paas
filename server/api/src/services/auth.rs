//! Autenticación: contraseñas (argon2id) y sesiones.
//!
//! El token de sesión es aleatorio (32 bytes); en la base de datos solo se
//! guarda su SHA-256. El primer usuario se crea con `setup` y queda como admin.

use std::sync::LazyLock;

use argon2::Argon2;
use argon2::password_hash::rand_core::{OsRng, RngCore};
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;

use crate::domain::{AuthStatus, User, validate};
use crate::error::{AppError, AppResult};
use crate::repositories::{sessions, users};
use crate::state::AppState;

/// Una sesión recién creada: el usuario y el token que va en la cookie.
pub struct Session {
    pub user: User,
    pub token: String,
}

pub fn hash_password(password: &str) -> AppResult<String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(anyhow::anyhow!("hash error: {e}")))
}

/// Hash de una contraseña cualquiera, calculado una vez. Se verifica contra él
/// cuando el correo no existe, para que el login tarde lo mismo en ambos casos
/// y no se pueda averiguar qué correos están registrados midiendo el tiempo.
static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| hash_password("dummy-password").unwrap_or_default());

fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|parsed| {
        Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok()
    })
}

/// SHA-256 de un token (en la base solo se guardan hashes de tokens).
pub(crate) fn hash_token(token: &str) -> Vec<u8> {
    use sha2::{Digest, Sha256};
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Token aleatorio de 256 bits, apto para URLs.
pub(crate) fn new_token() -> String {
    let mut bytes = [0u8; 32];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) async fn start_session(state: &AppState, user: User) -> AppResult<Session> {
    let token = new_token();
    let expires_at =
        time::OffsetDateTime::now_utc() + time::Duration::hours(state.config.session_hours);
    sessions::insert(&state.db, &hash_token(&token), user.id, expires_at).await?;
    Ok(Session { user, token })
}

/// Usuario dueño de un token de sesión vigente.
pub async fn user_from_token(state: &AppState, token: &str) -> AppResult<Option<User>> {
    Ok(sessions::find_user(&state.db, &hash_token(token)).await?)
}

pub async fn status(state: &AppState, user: Option<User>) -> AppResult<AuthStatus> {
    Ok(AuthStatus {
        needs_setup: !users::any_exists(&state.db).await?,
        user,
        oidc: state.oidc.as_ref().map(|o| o.config.name.clone()),
    })
}

#[derive(Deserialize)]
pub struct SetupInput {
    pub email: String,
    pub name: String,
    pub password: String,
}

/// Crea el primer usuario (administrador). Solo funciona si no hay ninguno.
pub async fn setup(state: &AppState, input: SetupInput) -> AppResult<Session> {
    let email = input.email.trim().to_lowercase();
    validate::email(&email)?;
    validate::display_name("name", &input.name)?;
    validate::password(&input.password)?;
    let hash = hash_password(&input.password)?;

    let mut tx = state.db.begin().await?;
    users::lock_table(&mut *tx).await?;
    if users::any_exists(&mut *tx).await? {
        return Err(AppError::Conflict("setup already completed".into()));
    }
    let created = users::insert(&mut *tx, &email, input.name.trim(), &hash, true).await?;
    tx.commit().await?;

    let user = User {
        id: created.id,
        email: created.email,
        name: created.name,
        is_admin: created.is_admin,
    };
    start_session(state, user).await
}

#[derive(Deserialize)]
pub struct LoginInput {
    pub email: String,
    pub password: String,
}

pub async fn login(state: &AppState, input: LoginInput) -> AppResult<Session> {
    let email = input.email.trim().to_lowercase();
    match users::find_with_hash(&state.db, &email).await? {
        Some(found) if verify_password(&input.password, &found.password_hash) => {
            start_session(state, found.user).await
        }
        Some(_) => Err(AppError::InvalidCredentials),
        None => {
            verify_password(&input.password, &DUMMY_HASH);
            Err(AppError::InvalidCredentials)
        }
    }
}

pub async fn logout(state: &AppState, token: &str) -> AppResult<()> {
    Ok(sessions::delete(&state.db, &hash_token(token)).await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_roundtrip() {
        let hash = hash_password("correct horse").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse", &hash));
        assert!(!verify_password("wrong", &hash));
        assert!(!verify_password("x", "not-a-hash"));
    }

    #[test]
    fn token_hash_is_stable() {
        assert_eq!(hash_token("abc"), hash_token("abc"));
        assert_ne!(hash_token("abc"), hash_token("abd"));
    }
}
