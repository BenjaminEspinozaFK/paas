//! Recursos `App` dentro del namespace de un proyecto, más sus streams en vivo.

use futures::stream::BoxStream;
use futures::{AsyncBufReadExt, StreamExt, stream};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{DeleteParams, ListParams, LogParams, Patch, PatchParams, PostParams};
use kube::runtime::watcher;
use kube::{Api, Client, ResourceExt};
use paas_core::{App, INSTANCE_LABEL};
use serde_json::Value;
use tracing::warn;

use crate::domain::{AppEvent, AppView, LogLine};

fn api(client: &Client, namespace: &str) -> Api<App> {
    Api::namespaced(client.clone(), namespace)
}

pub async fn list(client: &Client, namespace: &str) -> kube::Result<Vec<App>> {
    Ok(api(client, namespace)
        .list(&ListParams::default())
        .await?
        .items)
}

/// Todas las Apps del cluster (para detectar dominios repetidos entre proyectos).
pub async fn list_all(client: &Client) -> kube::Result<Vec<App>> {
    Ok(Api::<App>::all(client.clone())
        .list(&ListParams::default())
        .await?
        .items)
}

pub async fn get(client: &Client, namespace: &str, name: &str) -> kube::Result<App> {
    api(client, namespace).get(name).await
}

pub async fn create(client: &Client, namespace: &str, app: &App) -> kube::Result<App> {
    api(client, namespace)
        .create(&PostParams::default(), app)
        .await
}

/// Merge patch sobre `spec` (las listas, como `env`, se reemplazan completas).
pub async fn patch_spec(
    client: &Client,
    namespace: &str,
    name: &str,
    spec: Value,
) -> kube::Result<App> {
    api(client, namespace)
        .patch(
            name,
            &PatchParams::default(),
            &Patch::Merge(serde_json::json!({ "spec": spec })),
        )
        .await
}

pub async fn delete(client: &Client, namespace: &str, name: &str) -> kube::Result<()> {
    api(client, namespace)
        .delete(name, &DeleteParams::default())
        .await
        .map(|_| ())
}

/// Cambios en vivo de las Apps del namespace.
pub fn watch(client: &Client, namespace: &str) -> BoxStream<'static, AppEvent> {
    watcher(api(client, namespace), watcher::Config::default())
        .filter_map(|event| async move {
            match event {
                Ok(watcher::Event::Init) => Some(AppEvent::Reset),
                Ok(watcher::Event::InitApply(app) | watcher::Event::Apply(app)) => {
                    Some(AppEvent::Upsert(AppView::from(&app)))
                }
                Ok(watcher::Event::InitDone) => Some(AppEvent::Ready),
                Ok(watcher::Event::Delete(app)) => Some(AppEvent::Deleted(app.name_any())),
                Err(e) => {
                    warn!(error = %e, "app watch error");
                    None
                }
            }
        })
        .boxed()
}

/// Logs en vivo de todas las réplicas de una App, mezclados.
/// Devuelve `None` si todavía no hay réplicas de las que leer.
pub async fn logs(
    client: &Client,
    namespace: &str,
    app: &str,
) -> kube::Result<Option<BoxStream<'static, LogLine>>> {
    let pods: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let list = pods
        .list(&ListParams::default().labels(&format!("{INSTANCE_LABEL}={app}")))
        .await?;

    let params = LogParams {
        follow: true,
        tail_lines: Some(200),
        container: Some("app".into()),
        ..Default::default()
    };
    let mut streams = Vec::new();
    for pod in list.items {
        let name = pod.name_any();
        match pods.log_stream(&name, &params).await {
            Ok(reader) => streams.push(
                reader
                    .lines()
                    .filter_map(move |line| {
                        let pod = name.clone();
                        async move { line.ok().map(|line| LogLine { pod, line }) }
                    })
                    .boxed(),
            ),
            // Réplica aún arrancando (ContainerCreating, etc.): la omitimos.
            Err(e) => warn!(pod = %name, error = %e, "cannot stream logs"),
        }
    }
    Ok((!streams.is_empty()).then(|| stream::select_all(streams).boxed()))
}
