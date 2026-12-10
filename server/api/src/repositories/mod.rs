//! Acceso a Postgres. Solo SQL: ni permisos ni reglas de negocio.
//!
//! Las funciones que pueden ir dentro de una transacción reciben cualquier
//! `PgExecutor` (el pool o `&mut *tx`).

pub mod invites;
pub mod orgs;
pub mod projects;
pub mod sessions;
pub mod users;
