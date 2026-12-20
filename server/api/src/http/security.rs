//! Protecciones HTTP que aplican a todas las rutas.

use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::error::AppError;

/// Cabeceras de seguridad en todas las respuestas:
/// - nadie puede mostrar el panel dentro de un `<iframe>` (clickjacking);
/// - el navegador no adivina tipos de archivo (`nosniff`);
/// - las URLs del panel no se filtran completas a otros sitios.
pub async fn headers(req: Request, next: Next) -> Response {
    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("strict-origin-when-cross-origin"),
    );
    response
}

/// CSRF: rechaza las acciones (POST, PUT, PATCH, DELETE) que una página de otro
/// sitio intente enviar con la sesión de quien la visita. Importa sobre todo si
/// el panel y las apps comparten dominio (`panel.ejemplo.com` y
/// `app.ejemplo.com`): una app maliciosa podría, por ejemplo, reiniciar las apps
/// de quien la abra.
pub async fn same_origin(req: Request, next: Next) -> Response {
    let mutation = !matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if mutation && !from_same_origin(req.headers()) {
        return AppError::Forbidden.into_response();
    }
    next.run(req).await
}

fn from_same_origin(headers: &HeaderMap) -> bool {
    let get = |name| {
        headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    // Los navegadores actuales dicen de dónde viene cada petición.
    if let Some(site) = get(header::HeaderName::from_static("sec-fetch-site")) {
        return matches!(site, "same-origin" | "none");
    }
    // Navegadores antiguos: el origen debe ser este mismo host.
    match (get(header::ORIGIN), get(header::HOST)) {
        (Some(origin), Some(host)) => origin
            .split_once("://")
            .is_some_and(|(_, rest)| rest.eq_ignore_ascii_case(host)),
        (Some(_), None) => false,
        // Sin Origin no es un navegador (curl, el webhook de GitHub): no aplica.
        (None, _) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, value.parse().unwrap());
        }
        map
    }

    #[test]
    fn accepts_the_panel_and_non_browser_clients() {
        assert!(from_same_origin(&headers(&[(
            "sec-fetch-site",
            "same-origin"
        )])));
        assert!(from_same_origin(&headers(&[])), "curl o un webhook");
        assert!(from_same_origin(&headers(&[
            ("origin", "https://panel.ejemplo.com"),
            ("host", "panel.ejemplo.com"),
        ])));
    }

    #[test]
    fn rejects_other_sites_even_from_the_same_domain() {
        assert!(!from_same_origin(&headers(&[(
            "sec-fetch-site",
            "same-site"
        )])));
        assert!(!from_same_origin(&headers(&[(
            "sec-fetch-site",
            "cross-site"
        )])));
        assert!(!from_same_origin(&headers(&[
            ("origin", "https://app-malicioso.ejemplo.com"),
            ("host", "panel.ejemplo.com"),
        ])));
        assert!(!from_same_origin(&headers(&[
            ("origin", "null"),
            ("host", "panel.ejemplo.com"),
        ])));
    }
}
