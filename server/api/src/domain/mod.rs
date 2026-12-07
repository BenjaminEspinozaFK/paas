//! Dominio: los conceptos de la plataforma y sus reglas puras.
//! No conoce HTTP, SQL ni Kubernetes (salvo los tipos del CRD de `paas-core`).

pub mod models;
pub mod role;
pub mod validate;

pub use models::*;
pub use role::Role;
