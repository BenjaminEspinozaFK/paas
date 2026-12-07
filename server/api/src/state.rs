use kube::Client;
use sqlx::PgPool;

use crate::config::Config;

/// Estado compartido por todos los handlers (barato de clonar).
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub kube: Client,
    pub config: std::sync::Arc<Config>,
}
