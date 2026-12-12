//! Recursos `App` dentro del namespace de un proyecto, más sus streams en vivo.

use std::collections::HashSet;
use std::sync::Arc;

use futures::stream::BoxStream;
use futures::{AsyncBufReadExt, StreamExt, stream};
use k8s_openapi::api::core::v1::Pod;
use kube::api::{DeleteParams, ListParams, LogParams, Patch, PatchParams, PostParams};
use kube::runtime::watcher;
use kube::{Api, Client, ResourceExt};
use paas_core::{App, INSTANCE_LABEL};
use serde_json::Value;
use tokio::sync::{Mutex, mpsc};
use tracing::warn;

use crate::domain::{AppEvent, AppView, LogEvent};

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

/// Pone (`Some`) o quita (`None`) una anotación de la App.
pub async fn annotate(
    client: &Client,
    namespace: &str,
    name: &str,
    key: &str,
    value: Option<&str>,
) -> kube::Result<App> {
    api(client, namespace)
        .patch(
            name,
            &PatchParams::default(),
            &Patch::Merge(serde_json::json!({ "metadata": { "annotations": { key: value } } })),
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
                    Some(AppEvent::Upsert(Box::new(AppView::from(&app))))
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

/// Logs en vivo de todas las réplicas de una App.
///
/// Observa los pods de la App y abre un stream de logs por cada contenedor
/// que empieza a correr, así se suman solas las réplicas nuevas (al escalar,
/// redesplegar o reiniciar). Todo termina cuando quien escucha se desconecta.
pub fn logs(client: &Client, namespace: &str, app: &str) -> BoxStream<'static, LogEvent> {
    let pods: Api<Pod> = Api::namespaced(client.clone(), namespace);
    let selector = format!("{INSTANCE_LABEL}={app}");
    let (tx, rx) = mpsc::channel::<LogEvent>(512);

    tokio::spawn(async move {
        // Contenedores con stream abierto, por "pod#reinicios": si el contenedor
        // se reinicia dentro del mismo pod, se abre un stream nuevo.
        let streaming = Arc::new(Mutex::new(HashSet::<String>::new()));
        let mut initial_load = true;
        let mut events =
            watcher(pods.clone(), watcher::Config::default().labels(&selector)).boxed();

        loop {
            let event = tokio::select! {
                _ = tx.closed() => break,
                event = events.next() => match event {
                    Some(Ok(event)) => event,
                    Some(Err(e)) => {
                        warn!(error = %e, "pod watch error");
                        continue;
                    }
                    None => break,
                },
            };
            let pod = match event {
                watcher::Event::Init => continue,
                watcher::Event::InitDone => {
                    initial_load = false;
                    if streaming.lock().await.is_empty() {
                        let _ = tx.send(LogEvent::NoReplicas).await;
                    }
                    continue;
                }
                watcher::Event::InitApply(pod) | watcher::Event::Apply(pod) => pod,
                watcher::Event::Delete(_) => continue,
            };
            let name = pod.name_any();
            // Si el contenedor se cayó antes, lo que imprimió antes de morir es lo
            // que explica la falla: mostramos su último intento (una vez por caída),
            // antes que las líneas del intento actual.
            if let Some(restarts) = crashed_before(&pod) {
                let key = format!("{name}#previous{restarts}");
                if streaming.lock().await.insert(key) {
                    previous_attempt(&pods, &name, &tx).await;
                }
            }
            let Some(restarts) = running_app_container(&pod) else {
                continue;
            };
            let key = format!("{name}#{restarts}");
            if !streaming.lock().await.insert(key.clone()) {
                continue;
            }
            // Réplicas que ya corrían: últimas 200 líneas. Nuevas: desde el inicio.
            let params = LogParams {
                follow: true,
                tail_lines: initial_load.then_some(200),
                container: Some(APP_CONTAINER.into()),
                ..Default::default()
            };
            if !initial_load {
                let _ = tx.send(LogEvent::PodStarted(name.clone())).await;
            }
            tokio::spawn(stream_container(
                pods.clone(),
                name,
                params,
                tx.clone(),
                Arc::clone(&streaming),
                key,
            ));
        }
    });

    stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|e| (e, rx)) }).boxed()
}

/// Nombre del contenedor de la App dentro del pod (lo define el operator).
const APP_CONTAINER: &str = "app";

/// Reinicios del contenedor de la App, si está corriendo ahora.
fn running_app_container(pod: &Pod) -> Option<i32> {
    pod.status
        .as_ref()?
        .container_statuses
        .iter()
        .flatten()
        .find(|c| c.name == APP_CONTAINER && c.state.as_ref().is_some_and(|s| s.running.is_some()))
        .map(|c| c.restart_count)
}

/// Reinicios del contenedor de la App, si se cayó y eso todavía importa: no
/// está listo (se está cayendo ahora) o se cayó hace menos de 15 minutos.
/// Así no mostramos caídas viejas, como las de un reinicio del nodo.
fn crashed_before(pod: &Pod) -> Option<i32> {
    let recent = k8s_openapi::jiff::Timestamp::now().as_second() - RECENT_CRASH_SECONDS;
    pod.status
        .as_ref()?
        .container_statuses
        .iter()
        .flatten()
        .find(|c| {
            let finished = c
                .last_state
                .as_ref()
                .and_then(|s| s.terminated.as_ref())
                .map(|t| t.finished_at.as_ref().map_or(i64::MAX, |f| f.0.as_second()));
            c.name == APP_CONTAINER
                && c.restart_count > 0
                && finished.is_some_and(|at| !c.ready || at >= recent)
        })
        .map(|c| c.restart_count)
}

/// Una caída anterior se muestra si ocurrió hace menos de esto (segundos).
const RECENT_CRASH_SECONDS: i64 = 15 * 60;

/// Envía las últimas líneas del intento anterior de un contenedor caído.
async fn previous_attempt(pods: &Api<Pod>, pod: &str, tx: &mpsc::Sender<LogEvent>) {
    let params = LogParams {
        previous: true,
        tail_lines: Some(200),
        container: Some(APP_CONTAINER.into()),
        ..Default::default()
    };
    match pods.logs(pod, &params).await {
        Ok(text) => {
            if tx
                .send(LogEvent::PreviousAttempt(pod.to_string()))
                .await
                .is_err()
            {
                return;
            }
            for line in text.lines() {
                let event = LogEvent::Line {
                    pod: pod.to_string(),
                    line: line.to_string(),
                };
                if tx.send(event).await.is_err() {
                    return;
                }
            }
        }
        Err(e) => warn!(pod = %pod, error = %e, "cannot read previous logs"),
    }
}

/// Copia las líneas de un contenedor al canal hasta que termine o nadie escuche.
async fn stream_container(
    pods: Api<Pod>,
    pod: String,
    params: LogParams,
    tx: mpsc::Sender<LogEvent>,
    streaming: Arc<Mutex<HashSet<String>>>,
    key: String,
) {
    match pods.log_stream(&pod, &params).await {
        Ok(reader) => {
            let mut lines = reader.lines();
            loop {
                tokio::select! {
                    _ = tx.closed() => return,
                    line = lines.next() => match line {
                        Some(Ok(line)) => {
                            let event = LogEvent::Line { pod: pod.clone(), line };
                            if tx.send(event).await.is_err() {
                                return;
                            }
                        }
                        Some(Err(_)) | None => break,
                    },
                }
            }
            let _ = tx.send(LogEvent::PodEnded(pod)).await;
        }
        Err(e) => warn!(pod = %pod, error = %e, "cannot stream logs"),
    }
    streaming.lock().await.remove(&key);
}
