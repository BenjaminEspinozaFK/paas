//! Recursos `Database` de un proyecto y sus credenciales.

use std::collections::BTreeMap;

use futures::StreamExt;
use futures::stream::BoxStream;
use k8s_openapi::api::core::v1::Secret;
use kube::api::{DeleteParams, ListParams, PostParams};
use kube::runtime::watcher;
use kube::{Api, Client, ResourceExt};
use paas_core::{Database, database_secret_name};
use tracing::warn;

use crate::domain::DatabaseEvent;

fn api(client: &Client, namespace: &str) -> Api<Database> {
    Api::namespaced(client.clone(), namespace)
}

pub async fn list(client: &Client, namespace: &str) -> kube::Result<Vec<Database>> {
    Ok(api(client, namespace)
        .list(&ListParams::default())
        .await?
        .items)
}

pub async fn get(client: &Client, namespace: &str, name: &str) -> kube::Result<Option<Database>> {
    api(client, namespace).get_opt(name).await
}

pub async fn create(client: &Client, namespace: &str, db: &Database) -> kube::Result<Database> {
    api(client, namespace)
        .create(&PostParams::default(), db)
        .await
}

/// Borra la base. Kubernetes borra en cascada su StatefulSet, volumen y Secret.
pub async fn delete(client: &Client, namespace: &str, name: &str) -> kube::Result<()> {
    api(client, namespace)
        .delete(name, &DeleteParams::default())
        .await
        .map(|_| ())
}

/// Credenciales de la base (las genera el operator al crearla).
pub async fn credentials(
    client: &Client,
    namespace: &str,
    name: &str,
) -> kube::Result<Option<BTreeMap<String, String>>> {
    let secret = Api::<Secret>::namespaced(client.clone(), namespace)
        .get_opt(&database_secret_name(name))
        .await?;
    Ok(secret.map(|s| super::secrets::decode(s.data)))
}

/// Cambios en vivo de las bases del namespace.
pub fn watch(client: &Client, namespace: &str) -> BoxStream<'static, DatabaseEvent> {
    watcher(api(client, namespace), watcher::Config::default())
        .filter_map(|event| async move {
            match event {
                Ok(watcher::Event::Init) => Some(DatabaseEvent::Reset),
                Ok(watcher::Event::InitApply(db) | watcher::Event::Apply(db)) => {
                    Some(DatabaseEvent::Upsert(Box::new(db)))
                }
                Ok(watcher::Event::InitDone) => Some(DatabaseEvent::Ready),
                Ok(watcher::Event::Delete(db)) => Some(DatabaseEvent::Deleted(db.name_any())),
                Err(e) => {
                    warn!(error = %e, "database watch error");
                    None
                }
            }
        })
        .boxed()
}
