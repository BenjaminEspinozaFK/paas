//! Reglas de validación de nombres e identificadores.

use paas_core::EnvVar;

use crate::error::{AppError, AppResult};

/// Identificador apto para Kubernetes (DNS-1035): minúsculas, dígitos y
/// guiones, empieza con letra y no termina en guion.
pub fn slug(field: &'static str, value: &str, max_len: usize) -> AppResult<()> {
    let bytes = value.as_bytes();
    let valid = (2..=max_len).contains(&value.len())
        && bytes[0].is_ascii_lowercase()
        && !value.ends_with('-')
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(
            field,
            format!(
                "must be 2-{max_len} characters: lowercase letters, digits and '-', starting with a letter"
            ),
        ))
    }
}

/// Nombre legible (organizaciones, proyectos, personas).
pub fn display_name(field: &'static str, value: &str) -> AppResult<()> {
    if (1..=80).contains(&value.trim().chars().count()) {
        Ok(())
    } else {
        Err(AppError::validation(field, "must be 1-80 characters"))
    }
}

pub fn email(value: &str) -> AppResult<()> {
    let ok = value.len() <= 254
        && value
            .split_once('@')
            .is_some_and(|(user, domain)| !user.is_empty() && domain.contains('.'));
    if ok {
        Ok(())
    } else {
        Err(AppError::validation("email", "invalid email"))
    }
}

pub fn password(value: &str) -> AppResult<()> {
    if value.chars().count() >= 8 {
        Ok(())
    } else {
        Err(AppError::validation(
            "password",
            "must be at least 8 characters",
        ))
    }
}

/// Nombre de variable de entorno: letras, dígitos y `_`, sin empezar con dígito.
pub fn env_name(value: &str) -> AppResult<()> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && !value.as_bytes()[0].is_ascii_digit()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(
            "env",
            format!("invalid variable name: {value}"),
        ))
    }
}

/// Valida la parte configurable de una App.
pub fn app_spec(image: &str, port: i32, replicas: i32, env: &[EnvVar]) -> AppResult<()> {
    if image.trim().is_empty() || image.contains(char::is_whitespace) {
        return Err(AppError::validation("image", "invalid image reference"));
    }
    if !(1..=65535).contains(&port) {
        return Err(AppError::validation("port", "must be between 1 and 65535"));
    }
    if !(0..=20).contains(&replicas) {
        return Err(AppError::validation("replicas", "must be between 0 and 20"));
    }
    env.iter().try_for_each(|var| env_name(&var.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert!(slug("s", "acme", 30).is_ok());
        assert!(slug("s", "my-app-2", 30).is_ok());
        for bad in ["a", "Acme", "2app", "app-", "app_x", "app.x", ""] {
            assert!(slug("s", bad, 30).is_err(), "{bad} should be invalid");
        }
        assert!(slug("s", &"a".repeat(31), 30).is_err());
    }

    #[test]
    fn env_names() {
        assert!(env_name("DATABASE_URL").is_ok());
        assert!(env_name("_X1").is_ok());
        assert!(env_name("1X").is_err());
        assert!(env_name("MY-VAR").is_err());
    }

    #[test]
    fn emails() {
        assert!(email("ana@example.com").is_ok());
        assert!(email("ana@localhost").is_err());
        assert!(email("@example.com").is_err());
    }

    #[test]
    fn app_specs() {
        assert!(app_spec("nginx:1.27", 80, 1, &[]).is_ok());
        assert!(app_spec("", 80, 1, &[]).is_err());
        assert!(app_spec("bad image", 80, 1, &[]).is_err());
        assert!(app_spec("nginx", 0, 1, &[]).is_err());
        assert!(app_spec("nginx", 80, 21, &[]).is_err());
        let bad_env = [EnvVar {
            name: "1BAD".into(),
            value: String::new(),
        }];
        assert!(app_spec("nginx", 80, 1, &bad_env).is_err());
    }
}
