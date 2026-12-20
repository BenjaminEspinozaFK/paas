//! Mapa de URLs: qué handler atiende cada ruta.
//!
//! - `/api/v1/...`  API JSON (con sesión por cookie)
//! - `/healthz`     chequeo de salud
//! - todo lo demás  el frontend compilado (`client/build`), si existe

use axum::routing::{delete, get, post, put};
use axum::{Router, middleware};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;
use tracing::{info, warn};

use crate::error::AppError;
use crate::http::{apps, auth, builds, databases, invites, oidc, orgs, projects, security, users};
use crate::state::AppState;

const PROJECT: &str = "/orgs/{org}/projects/{project}";

fn api() -> Router<AppState> {
    Router::new()
        // Sesión
        .route("/auth/status", get(auth::status))
        .route("/auth/setup", post(auth::setup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/oidc/login", get(oidc::login))
        .route("/auth/oidc/callback", get(oidc::callback))
        // Usuarios (admin de plataforma)
        .route("/users", get(users::list).post(users::create))
        // Organizaciones y miembros
        .route("/orgs", get(orgs::list).post(orgs::create))
        .route("/orgs/{org}", get(orgs::get))
        .route("/orgs/{org}/expiration", put(orgs::set_expiration))
        .route(
            "/orgs/{org}/members",
            get(orgs::members).put(orgs::set_member),
        )
        .route("/orgs/{org}/members/{user_id}", delete(orgs::remove_member))
        // Invitaciones por link
        .route(
            "/orgs/{org}/invites",
            get(invites::list).post(invites::create),
        )
        .route("/orgs/{org}/invites/{id}", delete(invites::revoke))
        .route("/invites/{token}", get(invites::preview))
        .route("/invites/{token}/accept", post(invites::accept))
        .route("/invites/{token}/register", post(invites::register))
        // Proyectos
        .route(
            "/orgs/{org}/projects",
            get(projects::list).post(projects::create),
        )
        .route(PROJECT, get(projects::get).delete(projects::delete))
        .route(&format!("{PROJECT}/usage"), get(projects::usage))
        .route(&format!("{PROJECT}/quota"), put(projects::set_quota))
        .route(
            &format!("{PROJECT}/expiration"),
            put(projects::set_expiration),
        )
        // Apps
        .route(
            &format!("{PROJECT}/apps"),
            get(apps::list).post(apps::create),
        )
        .route(
            &format!("{PROJECT}/apps/{{app}}"),
            get(apps::get).patch(apps::update).delete(apps::delete),
        )
        // Builds desde Git
        .route(&format!("{PROJECT}/apps/{{app}}/builds"), get(builds::list))
        .route(
            &format!("{PROJECT}/apps/{{app}}/deploy"),
            post(builds::deploy),
        )
        .route(
            &format!("{PROJECT}/apps/{{app}}/builds/{{build}}/logs"),
            get(builds::logs),
        )
        // Webhook de GitHub (autenticado por firma HMAC, no por sesión)
        .route("/webhooks/github", post(builds::github_webhook))
        // Bases de datos
        .route(
            &format!("{PROJECT}/databases"),
            get(databases::list).post(databases::create),
        )
        .route(
            &format!("{PROJECT}/databases/{{database}}"),
            delete(databases::delete),
        )
        .route(
            &format!("{PROJECT}/databases/{{database}}/credentials"),
            get(databases::credentials),
        )
        // Estado en vivo de apps y bases del proyecto
        .route(&format!("{PROJECT}/events"), get(apps::events))
        .route(&format!("{PROJECT}/apps/{{app}}/logs"), get(apps::logs))
        .route(
            &format!("{PROJECT}/apps/{{app}}/restart"),
            post(apps::restart),
        )
        .route(&format!("{PROJECT}/apps/{{app}}/wake"), post(apps::wake))
        // Rutas /api desconocidas responden 404 en JSON, no el index.html del frontend.
        .fallback(|| async { AppError::NotFound("route") })
}

/// Despertador de las apps dormidas: cualquier ruta, en su propio puerto.
pub fn waker(state: AppState) -> Router {
    Router::new()
        .fallback(crate::http::waker::visit)
        .with_state(state)
}

pub fn router(state: AppState) -> Router {
    let web_dir = state.config.web_dir.clone();
    let mut app = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .nest(
            "/api/v1",
            api().layer(middleware::from_fn(security::same_origin)),
        );

    if web_dir.join("index.html").exists() {
        info!(dir = %web_dir.display(), "sirviendo el frontend");
        // SPA: cualquier ruta desconocida devuelve index.html y la resuelve el navegador.
        let spa = ServeDir::new(&web_dir).fallback(ServeFile::new(web_dir.join("index.html")));
        app = app.fallback_service(spa);
    } else {
        warn!(dir = %web_dir.display(), "frontend no compilado; solo API (compílalo con `make client`)");
    }
    app.layer(middleware::from_fn(security::headers))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
