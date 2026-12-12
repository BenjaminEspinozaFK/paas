//! Casos de uso: reglas de negocio y permisos.
//!
//! Cada función recibe al usuario que actúa, verifica que pueda hacerlo y
//! coordina `repositories` (Postgres) y `cluster` (Kubernetes).
//! No sabe nada de HTTP: devuelve modelos del dominio o `AppError`.

pub mod apps;
pub mod auth;
pub mod builds;
pub mod databases;
pub mod expiration;
pub mod invites;
pub mod oidc;
pub mod orgs;
pub mod projects;
pub mod users;
pub mod waker;
