//! Recursos `Build` de un proyecto y los logs de su Job de BuildKit.

use std::time::Duration;

use futures::stream::BoxStream;
use futures::{AsyncBufReadExt, StreamExt, stream};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{ListParams, LogParams, PostParams};
use kube::runtime::watcher;
use kube::{Api, Client, ResourceExt};
use paas_core::{BUILD_APP_LABEL, Build};
use tracing::warn;

use crate::domain::BuildEvent;

/// Etiquetas que el operator pone en los Jobs (ver operator/src/builder.rs).
const BUILD_NAMESPACE_LABEL: &str = "paas.dev/build-namespace";
const BUILD_NAME_LABEL: &str = "paas.dev/build-name";

fn api(client: &Client, namespace: &str) -> Api<Build> {
    Api::namespaced(client.clone(), namespace)
}

/// Builds de una App, del más nuevo al más antiguo.
pub async fn list_for_app(client: &Client, namespace: &str, app: &str) -> kube::Result<Vec<Build>> {
    let mut builds = api(client, namespace)
        .list(&ListParams::default().labels(&format!("{BUILD_APP_LABEL}={app}")))
        .await?
        .items;
    builds.sort_by_key(|b| std::cmp::Reverse(b.metadata.creation_timestamp.as_ref().map(|t| t.0)));
    Ok(builds)
}

pub async fn get(client: &Client, namespace: &str, name: &str) -> kube::Result<Option<Build>> {
    api(client, namespace).get_opt(name).await
}

pub async fn create(client: &Client, namespace: &str, build: &Build) -> kube::Result<Build> {
    api(client, namespace)
        .create(&PostParams::default(), build)
        .await
}

/// Cambios en vivo de los builds del namespace.
pub fn watch(client: &Client, namespace: &str) -> BoxStream<'static, BuildEvent> {
    watcher(api(client, namespace), watcher::Config::default())
        .filter_map(|event| async move {
            match event {
                Ok(watcher::Event::InitApply(b) | watcher::Event::Apply(b)) => {
                    Some(BuildEvent::Upsert(Box::new(b)))
                }
                Ok(watcher::Event::Delete(b)) => Some(BuildEvent::Deleted(b.name_any())),
                Ok(_) => None,
                Err(e) => {
                    warn!(error = %e, "build watch error");
                    None
                }
            }
        })
        .boxed()
}

/// Línea del log de un build, o aviso de que el log ya no existe.
pub enum BuildLog {
    Line(String),
    /// El pod ya no existe: los Jobs se borran 6 horas después de terminar.
    Unavailable,
}

/// Logs de un build. El stream responde de inmediato: por dentro espera a que
/// el pod del build arranque (hasta 2 minutos) y luego sigue sus líneas hasta
/// que termina.
pub fn logs(
    client: &Client,
    builds_namespace: &str,
    namespace: &str,
    build: &str,
) -> BoxStream<'static, BuildLog> {
    let pods: Api<Pod> = Api::namespaced(client.clone(), builds_namespace);
    let selector = ListParams::default().labels(&format!(
        "{BUILD_NAMESPACE_LABEL}={namespace},{BUILD_NAME_LABEL}={build}"
    ));
    let start = async move {
        for _ in 0..60 {
            let pod = match pods.list(&selector).await {
                Ok(list) => list.items.into_iter().next(),
                Err(e) => {
                    warn!(error = %e, "cannot list build pods");
                    None
                }
            };
            if let Some(pod) = pod {
                let started = pod
                    .status
                    .as_ref()
                    .and_then(|s| s.phase.as_deref())
                    .is_some_and(|phase| phase != "Pending");
                if started {
                    let params = LogParams {
                        follow: true,
                        ..Default::default()
                    };
                    return match pods.log_stream(&pod.name_any(), &params).await {
                        Ok(reader) => reader
                            .lines()
                            .filter_map(|l| async move { l.ok().map(BuildLog::Line) })
                            .boxed(),
                        Err(_) => stream::iter([BuildLog::Unavailable]).boxed(),
                    };
                }
            }
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        stream::iter([BuildLog::Unavailable]).boxed()
    };
    stream::once(start).flatten().boxed()
}
