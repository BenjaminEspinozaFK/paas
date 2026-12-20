//! Capa HTTP: handlers delgados.
//!
//! Cada handler extrae datos de la petición (ruta, JSON, cookie), llama a un
//! servicio y convierte el resultado en respuesta. Sin lógica de negocio.

pub mod apps;
pub mod auth;
pub mod builds;
pub mod databases;
pub mod error;
pub mod extract;
pub mod invites;
pub mod oidc;
pub mod orgs;
pub mod projects;
pub mod security;
pub mod users;
pub mod waker;
