//! El recurso `Database`: una base de datos administrada por la plataforma.
//!
//! El usuario pide "una Postgres" y el operator crea un StatefulSet con volumen
//! persistente, un Service en el puerto 5432 y un Secret con credenciales
//! aleatorias. Las Apps se conectan con `spec.database`.

use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::AppIssue;

/// Puerto estándar de Postgres (el Service de la base lo expone tal cual).
pub const POSTGRES_PORT: i32 = 5432;
/// Usuario y base de datos que se crean dentro de cada Postgres.
pub const POSTGRES_USER: &str = "app";
pub const POSTGRES_DB: &str = "app";

/// Versiones de Postgres ofrecidas. La primera es la recomendada.
pub const POSTGRES_VERSIONS: [&str; 3] = ["17", "16", "18"];

/// Secret con las credenciales de una base de datos.
pub fn database_secret_name(database: &str) -> String {
    format!("{database}-credentials")
}

/// Variables que recibe una App conectada a una base (claves del Secret).
pub const DATABASE_ENV_KEYS: [&str; 6] = [
    "DATABASE_URL",
    "PGHOST",
    "PGPORT",
    "PGUSER",
    "PGPASSWORD",
    "PGDATABASE",
];

#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
#[kube(
    group = "paas.dev",
    version = "v1alpha1",
    kind = "Database",
    plural = "databases",
    shortname = "pdb",
    namespaced,
    status = "DatabaseStatus",
    printcolumn = r#"{"name":"Engine","type":"string","jsonPath":".spec.engine"}"#,
    printcolumn = r#"{"name":"Version","type":"string","jsonPath":".spec.version"}"#,
    printcolumn = r#"{"name":"Storage","type":"string","jsonPath":".spec.storage"}"#,
    printcolumn = r#"{"name":"Phase","type":"string","jsonPath":".status.phase"}"#,
    printcolumn = r#"{"name":"Age","type":"date","jsonPath":".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseSpec {
    #[serde(default)]
    pub engine: DatabaseEngine,
    /// Versión mayor, por ejemplo `17`. No se puede cambiar después de crearla.
    #[serde(default = "default_version")]
    pub version: String,
    /// Tamaño del volumen, por ejemplo `1Gi`.
    #[serde(default = "default_storage")]
    pub storage: String,
}

fn default_version() -> String {
    POSTGRES_VERSIONS[0].to_string()
}

fn default_storage() -> String {
    "1Gi".to_string()
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq, JsonSchema)]
pub enum DatabaseEngine {
    #[default]
    Postgres,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DatabaseStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<DatabasePhase>,
    /// Nombre con el que las Apps del proyecto llegan a la base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<AppIssue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
pub enum DatabasePhase {
    /// Recién creada; el operator aún no la procesa.
    Pending,
    /// Creando el volumen o arrancando Postgres.
    Provisioning,
    /// Lista para recibir conexiones.
    Ready,
    /// No logró arrancar (ver `issue`).
    Failed,
    /// Apagada porque el proyecto o la organización venció (los datos se conservan).
    Suspended,
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::CustomResourceExt;

    #[test]
    fn defaults_to_recommended_postgres() {
        let spec: DatabaseSpec = serde_json::from_str("{}").unwrap();
        assert_eq!(spec.engine, DatabaseEngine::Postgres);
        assert_eq!(spec.version, "17");
        assert_eq!(spec.storage, "1Gi");
    }

    #[test]
    fn crd_identity() {
        let crd = Database::crd();
        assert_eq!(crd.spec.names.kind, "Database");
        assert_eq!(crd.spec.names.plural, "databases");
    }
}
