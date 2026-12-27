//! Traducción de `AppError` a respuestas HTTP:
//! `{ "error": "<código>", "message": "...", "field": "..." }`.
//! El frontend traduce el `error` (código estable) al idioma del usuario.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use tracing::error;

use crate::error::AppError;

fn status_and_code(err: &AppError) -> (StatusCode, &'static str) {
    match err {
        AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
        AppError::InvalidCredentials => (StatusCode::UNAUTHORIZED, "invalid_credentials"),
        AppError::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
        AppError::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
        AppError::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
        AppError::Validation { .. } => (StatusCode::UNPROCESSABLE_ENTITY, "validation"),
        AppError::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),
        AppError::StillDeleting => (StatusCode::CONFLICT, "still_deleting"),
        AppError::QuotaExceeded(_) => (StatusCode::CONFLICT, "quota_exceeded"),
        AppError::Expired => (StatusCode::FORBIDDEN, "project_expired"),
        AppError::TooManyRequests(_) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
        AppError::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code) = status_and_code(&self);
        if let Self::Internal(e) = &self {
            // El detalle va al log, nunca al cliente.
            error!(error = ?e, "internal error");
        }
        let mut body = json!({ "error": code, "message": self.to_string() });
        if let Self::Validation { field, .. } = &self {
            body["field"] = json!(field);
        }
        let mut response = (status, Json(body)).into_response();
        if let Self::TooManyRequests(wait) = &self
            && let Ok(value) = wait.to_string().parse()
        {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, value);
        }
        response
    }
}
