//! Error de la aplicación, compartido por todas las capas.
//!
//! Las capas internas devuelven `AppError`; la capa `http` lo traduce a una
//! respuesta JSON (ver `http::error`). Así los servicios no saben nada de HTTP.

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("not authenticated")]
    Unauthorized,
    #[error("invalid email or password")]
    InvalidCredentials,
    #[error("permission denied")]
    Forbidden,
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("{0}")]
    Conflict(String),
    #[error("{message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("{0}")]
    BadRequest(String),
    /// El proyecto (o su organización) venció: no se puede cambiar ni encender.
    #[error("this project has expired")]
    Expired,
    /// Un proyecto con ese nombre se acaba de borrar y Kubernetes todavía está
    /// terminando de limpiarlo: hay que esperar un momento.
    #[error("a project with that name is still being deleted; try again in a minute")]
    StillDeleting,
    /// El proyecto llegó al tope de su cuota (de recursos o de objetos).
    #[error("{0}")]
    QuotaExceeded(String),
    /// Demasiados intentos: hay que esperar estos segundos.
    #[error("too many attempts, try again in {0} seconds")]
    TooManyRequests(u64),
    #[error("internal error")]
    Internal(#[from] anyhow::Error),
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn validation(field: &'static str, message: impl Into<String>) -> Self {
        Self::Validation {
            field,
            message: message.into(),
        }
    }

    /// Reemplaza un `NotFound` genérico por uno con nombre (p. ej. "app").
    pub fn not_found_as(self, what: &'static str) -> Self {
        match self {
            Self::NotFound(_) => Self::NotFound(what),
            other => other,
        }
    }

    /// Reemplaza un `Conflict` genérico por un mensaje más claro.
    pub fn conflict_as(self, message: &str) -> Self {
        match self {
            Self::Conflict(_) => Self::Conflict(message.into()),
            other => other,
        }
    }
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        match &e {
            sqlx::Error::Database(db) if db.is_unique_violation() => {
                Self::Conflict("already exists".into())
            }
            _ => Self::Internal(e.into()),
        }
    }
}

impl From<kube::Error> for AppError {
    fn from(e: kube::Error) -> Self {
        match &e {
            kube::Error::Api(status) if status.code == 404 => Self::NotFound("resource"),
            kube::Error::Api(status) if status.code == 409 => {
                Self::Conflict(status.message.clone())
            }
            // 403 por cuota: el proyecto llegó a su tope de objetos o recursos.
            kube::Error::Api(status)
                if status.code == 403 && status.message.contains("exceeded quota") =>
            {
                Self::QuotaExceeded(status.message.clone())
            }
            // 422: Kubernetes rechazó el objeto (por ejemplo, validación del CRD).
            kube::Error::Api(status) if status.code == 422 => {
                Self::BadRequest(status.message.clone())
            }
            _ => Self::Internal(e.into()),
        }
    }
}
