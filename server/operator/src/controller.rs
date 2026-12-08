//! El bucle de reconciliación: lleva el cluster al estado que describe cada `App`.
//!
//! Se ejecuta cada vez que cambia una App o alguno de los recursos que le
//! pertenecen (Deployment, Service, Ingress), y además periódicamente.

use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use k8s_openapi::api::apps::v1::Deployment;
use k8s_openapi::api::core::v1::{Pod, Service};
use k8s_openapi::api::networking::v1::{Ingress, NetworkPolicy};
use k8s_openapi::jiff::Timestamp;
use kube::api::{ListParams, Patch, PatchParams};
use kube::runtime::controller::{Action, Controller};
use kube::runtime::reflector::ObjectRef;
use kube::runtime::watcher;
use kube::{Api, Client, Resource, ResourceExt};
use paas_core::{App, AppPhase, FIELD_MANAGER, INSTANCE_LABEL, MANAGED_BY_LABEL, MANAGED_BY_VALUE};
use serde_json::json;
use tracing::{info, warn};

use crate::config::Config;
use crate::{diagnose, resources, status};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Kubernetes API error: {0}")]
    Kube(#[from] kube::Error),
    #[error("App is missing {0}")]
    MissingField(&'static str),
}

struct Context {
    client: Client,
    config: Config,
}

pub async fn run(client: Client, config: Config) -> anyhow::Result<()> {
    let apps = Api::<App>::all(client.clone());

    // Falla temprano y con un mensaje claro si el CRD no está instalado.
    if let Err(e) = apps.list(&ListParams::default().limit(1)).await {
        anyhow::bail!(
            "no se pudo listar Apps ({e}). ¿Instalaste el CRD? Ejecuta `make install-crd`"
        );
    }

    // Solo observamos los recursos que creamos nosotros.
    let owned =
        watcher::Config::default().labels(&format!("{MANAGED_BY_LABEL}={MANAGED_BY_VALUE}"));
    let ctx = Arc::new(Context {
        client: client.clone(),
        config,
    });

    info!("operator iniciado, esperando Apps…");
    Controller::new(apps, watcher::Config::default())
        .owns(Api::<Deployment>::all(client.clone()), owned.clone())
        .owns(Api::<Service>::all(client.clone()), owned.clone())
        .owns(Api::<Ingress>::all(client.clone()), owned.clone())
        // Los pods pertenecen al ReplicaSet, no a la App: los relacionamos por
        // etiqueta para diagnosticar apenas una réplica falla.
        .watches(Api::<Pod>::all(client), owned, app_of_pod)
        .shutdown_on_signal()
        .run(reconcile, error_policy, ctx)
        .for_each(|result| async move {
            match result {
                Ok((obj, _)) => info!(app = %obj.name, namespace = ?obj.namespace, "reconciliada"),
                Err(e) => warn!(error = %e, "fallo de reconciliación"),
            }
        })
        .await;
    info!("operator detenido");
    Ok(())
}

/// App dueña de un pod, según su etiqueta `app.kubernetes.io/instance`.
fn app_of_pod(pod: Pod) -> Option<ObjectRef<App>> {
    let app = pod.labels().get(INSTANCE_LABEL)?;
    Some(ObjectRef::new(app).within(&pod.namespace()?))
}

async fn reconcile(app: Arc<App>, ctx: Arc<Context>) -> Result<Action, Error> {
    let name = app.name_any();
    let namespace = app
        .namespace()
        .ok_or(Error::MissingField("metadata.namespace"))?;
    let owner = app
        .controller_owner_ref(&())
        .ok_or(Error::MissingField("metadata.uid"))?;
    let host = ctx
        .config
        .host_for(&name, &namespace, app.spec.host.as_deref());

    // Server-side apply: declaramos el estado deseado completo y Kubernetes
    // calcula la diferencia. Es idempotente: aplicarlo dos veces no cambia nada.
    let apply = PatchParams::apply(FIELD_MANAGER).force();
    let client = &ctx.client;

    let deployment = Api::<Deployment>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply,
            &Patch::Apply(resources::deployment(&app, &name, &namespace, &owner)),
        )
        .await?;
    Api::<Service>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply,
            &Patch::Apply(resources::service(&name, &namespace, &owner)),
        )
        .await?;
    Api::<Ingress>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply,
            &Patch::Apply(resources::ingress(
                &name,
                &namespace,
                &host,
                &owner,
                &ctx.config,
            )),
        )
        .await?;

    // Aislamiento de red del proyecto (idempotente: una por namespace).
    Api::<NetworkPolicy>::namespaced(client.clone(), &namespace)
        .patch(
            resources::ISOLATION_POLICY,
            &apply,
            &Patch::Apply(resources::network_policy(
                &namespace,
                &ctx.config.ingress_namespace,
            )),
        )
        .await?;

    // Diagnóstico a partir de las réplicas reales.
    let pods = Api::<Pod>::namespaced(client.clone(), &namespace)
        .list(&ListParams::default().labels(&format!("{INSTANCE_LABEL}={name}")))
        .await?
        .items;
    let diagnosis = diagnose::diagnose(&pods, app.spec.port, Timestamp::now());
    let status = status::compute(
        &app,
        &deployment,
        ctx.config.url_for(&host),
        diagnosis,
        diagnose::restarts(&pods),
    );
    let settled = matches!(status.phase, Some(AppPhase::Running | AppPhase::Stopped));
    let status_patch = json!({
        "apiVersion": App::api_version(&()),
        "kind": App::kind(&()),
        "status": status,
    });
    Api::<App>::namespaced(client.clone(), &namespace)
        .patch_status(&name, &apply, &Patch::Apply(status_patch))
        .await?;

    // Los cambios en pods y Deployment ya disparan reconciliaciones. Mientras la
    // App no esté estable revisamos seguido: algunos problemas (como un puerto
    // equivocado) se detectan por tiempo, no por un evento.
    let every = if settled { 300 } else { 15 };
    Ok(Action::requeue(Duration::from_secs(every)))
}

fn error_policy(app: Arc<App>, error: &Error, _ctx: Arc<Context>) -> Action {
    warn!(app = %app.name_any(), %error, "reintentando en 15s");
    Action::requeue(Duration::from_secs(15))
}
