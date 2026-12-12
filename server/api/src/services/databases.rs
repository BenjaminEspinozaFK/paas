//! Bases de datos de un proyecto: alta, baja, credenciales y stream en vivo.

use futures::StreamExt;
use futures::stream::BoxStream;
use kube::ResourceExt;
use paas_core::{Database, DatabaseEngine, DatabaseSpec, POSTGRES_VERSIONS};
use serde::Deserialize;

use crate::cluster;
use crate::domain::{DatabaseCredentials, DatabaseEvent, DatabaseView, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::services::apps::{Target, target};
use crate::state::AppState;

/// Un nombre inválido no puede existir: 404 (y no llega a Kubernetes).
fn db_name(name: &str) -> AppResult<()> {
    validate::slug("name", name, 40).map_err(|_| AppError::NotFound("database"))
}

pub async fn list(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
) -> AppResult<Vec<DatabaseView>> {
    let t = target(state, user, org, project, Role::Viewer).await?;
    let mut dbs: Vec<DatabaseView> = cluster::databases::list(&state.kube, &t.namespace)
        .await?
        .iter()
        .map(DatabaseView::from)
        .collect();
    dbs.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(dbs)
}

#[derive(Deserialize)]
pub struct CreateDatabase {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub storage: Option<String>,
}

pub async fn create(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    input: CreateDatabase,
) -> AppResult<DatabaseView> {
    let t = target(state, user, org, project, Role::Developer).await?;
    t.ensure_active()?;
    validate::slug("name", &input.name, 40)?;
    let version = input
        .version
        .unwrap_or_else(|| POSTGRES_VERSIONS[0].to_string());
    validate::postgres_version(&version)?;
    let storage = input.storage.unwrap_or_else(|| "1Gi".to_string());
    validate::storage(&storage)?;
    // Apps y bases comparten nombres de Service dentro del proyecto.
    if cluster::apps::get(&state.kube, &t.namespace, &input.name)
        .await
        .is_ok()
    {
        return Err(AppError::Conflict(
            "an app with that name already exists".into(),
        ));
    }

    let db = Database::new(
        &input.name,
        DatabaseSpec {
            engine: DatabaseEngine::Postgres,
            version,
            storage,
        },
    );
    let created = cluster::databases::create(&state.kube, &t.namespace, &db)
        .await
        .map_err(|e| AppError::from(e).conflict_as("a database with that name already exists"))?;
    Ok(DatabaseView::from(&created))
}

/// Borra la base y **sus datos**. No se permite si hay Apps conectadas.
pub async fn delete(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<()> {
    db_name(name)?;
    let t = target(state, user, org, project, Role::Developer).await?;
    let linked: Vec<String> = cluster::apps::list(&state.kube, &t.namespace)
        .await?
        .iter()
        .filter(|app| app.spec.database.as_deref() == Some(name))
        .map(|app| app.name_any())
        .collect();
    if !linked.is_empty() {
        return Err(AppError::Conflict(format!(
            "disconnect it first from: {}",
            linked.join(", ")
        )));
    }
    cluster::databases::delete(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("database"))
}

/// Credenciales para conectarse (por ejemplo, desde un cliente SQL).
pub async fn credentials(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<DatabaseCredentials> {
    db_name(name)?;
    let Target { namespace, .. } = target(state, user, org, project, Role::Developer).await?;
    let data = cluster::databases::credentials(&state.kube, &namespace, name)
        .await?
        // El operator crea el Secret unos segundos después de la base.
        .ok_or(AppError::NotFound("credentials"))?;
    let get = |key: &str| data.get(key).cloned().unwrap_or_default();
    Ok(DatabaseCredentials {
        host: get("PGHOST"),
        port: get("PGPORT"),
        user: get("PGUSER"),
        password: get("PGPASSWORD"),
        database: get("PGDATABASE"),
        url: get("DATABASE_URL"),
    })
}

/// Cambios en vivo de las bases del proyecto.
pub async fn watch(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
) -> AppResult<BoxStream<'static, DatabaseEvent>> {
    let t = target(state, user, org, project, Role::Viewer).await?;
    Ok(cluster::databases::watch(&state.kube, &t.namespace).boxed())
}
