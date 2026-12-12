//! Los bucles de reconciliación: llevan el cluster al estado que describe cada
//! `App`, `Database` y `Build` (este último en `builds.rs`).
//!
//! Se ejecutan cada vez que cambia el recurso o algo que le pertenece
//! (Deployment, StatefulSet, Service, Ingress, pods), y además periódicamente.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt;
use k8s_openapi::api::apps::v1::{Deployment, StatefulSet};
use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::{Pod, Secret, Service};
use k8s_openapi::api::networking::v1::{Ingress, NetworkPolicy};
use k8s_openapi::jiff::Timestamp;
use kube::api::{DeleteParams, DynamicObject, ListParams, Patch, PatchParams, PostParams};
use kube::runtime::controller::{Action, Controller};
use kube::runtime::reflector::ObjectRef;
use kube::runtime::watcher;
use kube::{Api, Client, Resource, ResourceExt};
use paas_core::{
    App, AppIssue, AppPhase, AppStatus, Build, BuildPhase, BuildSummary, COMPONENT_LABEL, Database,
    DatabasePhase, DatabaseStatus, FIELD_MANAGER, INSTANCE_LABEL, MANAGED_BY_LABEL,
    MANAGED_BY_VALUE, POSTGRES_PORT, SUSPENDED_ANNOTATION, database_secret_name,
};
use serde_json::json;
use tokio::sync::Mutex;
use tracing::{info, warn};

use crate::config::Config;
use crate::{builds, database, diagnose, resources, sleep, status};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Kubernetes API error: {0}")]
    Kube(#[from] kube::Error),
    #[error("resource is missing {0}")]
    MissingField(&'static str),
}

pub struct Context {
    pub client: Client,
    pub config: Config,
    /// Cliente HTTP para consultar repos git y la API de GitHub.
    pub http: reqwest::Client,
    /// Última revisión de la rama de cada App (para no consultar de más).
    pub last_poll: Mutex<HashMap<String, Instant>>,
}

pub async fn run(client: Client, config: Config) -> anyhow::Result<()> {
    // Falla temprano y con un mensaje claro si los CRDs no están instalados.
    let apps = Api::<App>::all(client.clone());
    let databases = Api::<Database>::all(client.clone());
    if let Err(e) = apps.list(&ListParams::default().limit(1)).await {
        anyhow::bail!(
            "no se pudo listar Apps ({e}). ¿Instalaste los CRDs? Ejecuta `make install-crd`"
        );
    }
    let builds = Api::<Build>::all(client.clone());
    if let Err(e) = builds.list(&ListParams::default().limit(1)).await {
        anyhow::bail!(
            "no se pudo listar Builds ({e}). ¿Instalaste los CRDs? Ejecuta `make install-crd`"
        );
    }
    if let Err(e) = databases.list(&ListParams::default().limit(1)).await {
        anyhow::bail!(
            "no se pudo listar Databases ({e}). ¿Instalaste los CRDs? Ejecuta `make install-crd`"
        );
    }

    // Solo observamos los recursos que creamos nosotros.
    let managed = format!("{MANAGED_BY_LABEL}={MANAGED_BY_VALUE}");
    let owned = watcher::Config::default().labels(&managed);
    let app_pods = watcher::Config::default().labels(&format!("{managed},!{COMPONENT_LABEL}"));
    let database_pods = watcher::Config::default().labels(&format!(
        "{managed},{COMPONENT_LABEL}={}",
        database::DATABASE_COMPONENT
    ));
    let builds_namespace = config.builds_namespace.clone();
    let ctx = Arc::new(Context {
        client: client.clone(),
        config,
        http: paas_core::git::http_client(),
        last_poll: Mutex::new(HashMap::new()),
    });

    info!("operator iniciado, esperando Apps y Databases…");
    let app_controller = Controller::new(apps, watcher::Config::default())
        .owns(Api::<Deployment>::all(client.clone()), owned.clone())
        .owns(Api::<Service>::all(client.clone()), owned.clone())
        .owns(Api::<Ingress>::all(client.clone()), owned.clone())
        // Los pods pertenecen al ReplicaSet, no a la App: los relacionamos por
        // etiqueta para diagnosticar apenas una réplica falla.
        .watches(
            Api::<Pod>::all(client.clone()),
            app_pods,
            owner_of_pod::<App>,
        )
        // El estado de la App muestra su último build.
        .watches(
            builds.clone(),
            watcher::Config::default(),
            builds::app_of_build,
        )
        .shutdown_on_signal()
        .run(reconcile_app, error_policy, ctx.clone())
        .for_each(|result| async move {
            match result {
                Ok((obj, _)) => {
                    info!(app = %obj.name, namespace = ?obj.namespace, "app reconciliada")
                }
                Err(e) => warn!(error = %e, "fallo de reconciliación de app"),
            }
        });

    let database_controller = Controller::new(databases, watcher::Config::default())
        .owns(Api::<StatefulSet>::all(client.clone()), owned.clone())
        .owns(Api::<Service>::all(client.clone()), owned.clone())
        .watches(
            Api::<Pod>::all(client.clone()),
            database_pods,
            owner_of_pod::<Database>,
        )
        .shutdown_on_signal()
        .run(reconcile_database, error_policy, ctx.clone())
        .for_each(|result| async move {
            match result {
                Ok((obj, _)) => {
                    info!(database = %obj.name, namespace = ?obj.namespace, "base reconciliada")
                }
                Err(e) => warn!(error = %e, "fallo de reconciliación de base"),
            }
        });

    let build_controller = Controller::new(builds, watcher::Config::default())
        // Los Jobs viven en otro namespace: se relacionan por etiquetas.
        .watches(
            Api::<Job>::namespaced(client.clone(), &builds_namespace),
            owned.clone(),
            builds::build_of_job,
        )
        .shutdown_on_signal()
        .run(builds::reconcile_build, error_policy, ctx.clone())
        .for_each(|result| async move {
            if let Err(e) = result {
                warn!(error = %e, "fallo de reconciliación de build");
            }
        });

    futures::join!(
        app_controller,
        database_controller,
        build_controller,
        sleep::run(ctx.clone()),
    );
    info!("operator detenido");
    Ok(())
}

/// Recurso dueño de un pod, según su etiqueta `app.kubernetes.io/instance`.
fn owner_of_pod<K>(pod: Pod) -> Option<ObjectRef<K>>
where
    K: Resource<DynamicType = ()>,
{
    let name = pod.labels().get(INSTANCE_LABEL)?;
    Some(ObjectRef::new(name).within(&pod.namespace()?))
}

/// Server-side apply: declaramos el estado deseado completo y Kubernetes
/// calcula la diferencia. Es idempotente: aplicarlo dos veces no cambia nada.
fn apply() -> PatchParams {
    PatchParams::apply(FIELD_MANAGER).force()
}

/// Aislamiento de red del proyecto (idempotente: una por namespace).
async fn ensure_isolation(ctx: &Context, namespace: &str) -> Result<(), Error> {
    Api::<NetworkPolicy>::namespaced(ctx.client.clone(), namespace)
        .patch(
            resources::ISOLATION_POLICY,
            &apply(),
            &Patch::Apply(resources::network_policy(
                namespace,
                &ctx.config.ingress_namespace,
            )),
        )
        .await?;
    Ok(())
}

async fn pods_of(ctx: &Context, namespace: &str, selector: &str) -> Result<Vec<Pod>, Error> {
    Ok(Api::<Pod>::namespaced(ctx.client.clone(), namespace)
        .list(&ListParams::default().labels(selector))
        .await?
        .items)
}

// ---------- Apps ----------

async fn reconcile_app(app: Arc<App>, ctx: Arc<Context>) -> Result<Action, Error> {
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
    let client = &ctx.client;

    // Apps que se construyen desde Git: build inicial y revisión de la rama.
    let mut app_builds = builds::list_builds(&ctx, &namespace, &name).await?;
    if let Some(created) = builds::ensure_source_builds(&ctx, &app, &app_builds).await {
        app_builds.insert(0, created);
    }
    let latest_build = app_builds.first().map(builds::summary);
    let poll_every = app
        .spec
        .source
        .as_ref()
        .filter(|s| s.auto_deploy && ctx.config.git_poll_seconds > 0)
        .map(|_| ctx.config.git_poll_seconds.max(30));

    if app.spec.image.is_empty() {
        // Todavía no hay imagen (esperando el primer build): publicamos el
        // Service y la URL, pero no hay réplicas que crear.
        return waiting_for_image(&ctx, &app, &namespace, &host, &owner, latest_build).await;
    }

    let deployment = Api::<Deployment>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply(),
            &Patch::Apply(resources::deployment(&app, &name, &namespace, &owner)),
        )
        .await?;
    Api::<Service>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply(),
            &Patch::Apply(resources::service(&name, &namespace, &owner)),
        )
        .await?;
    let ready = deployment
        .status
        .as_ref()
        .and_then(|s| s.ready_replicas)
        .unwrap_or(0);
    let waking = waking_backends(&ctx, &app, &namespace, ready).await?;
    apply_routing(
        &ctx,
        &namespace,
        &name,
        resources::routing(&app, &name, &namespace, &host, &owner, &ctx.config, &waking),
    )
    .await?;
    ensure_isolation(&ctx, &namespace).await?;

    // Diagnóstico a partir de las réplicas reales.
    let pods = pods_of(
        &ctx,
        &namespace,
        &format!("{INSTANCE_LABEL}={name},!{COMPONENT_LABEL}"),
    )
    .await?;
    let diagnosis = diagnose::diagnose(&pods, app.spec.port, Timestamp::now());
    let status = status::compute(
        &app,
        &deployment,
        ctx.config.url_for(&host),
        diagnosis,
        diagnose::restarts(&pods),
    );
    let status = AppStatus {
        latest_build,
        ..status
    };
    let settled = matches!(status.phase, Some(AppPhase::Running | AppPhase::Stopped));
    Api::<App>::namespaced(client.clone(), &namespace)
        .patch_status(
            &name,
            &apply(),
            &Patch::Apply(json!({
                "apiVersion": App::api_version(&()),
                "kind": App::kind(&()),
                "status": status,
            })),
        )
        .await?;

    // Mientras la App no esté estable revisamos seguido: algunos problemas
    // (como un puerto equivocado) se detectan por tiempo, no por un evento.
    let every = if !waking.is_empty() {
        // Para devolverle el tráfico a la app (o a sus rutas) apenas esté lista.
        5
    } else if settled {
        300
    } else {
        15
    };
    let every = poll_every.map_or(every, |poll| every.min(poll));
    Ok(Action::requeue(Duration::from_secs(every)))
}

/// App sin imagen todavía: solo Service, rutas y estado según su build.
async fn waiting_for_image(
    ctx: &Context,
    app: &App,
    namespace: &str,
    host: &str,
    owner: &k8s_openapi::apimachinery::pkg::apis::meta::v1::OwnerReference,
    latest_build: Option<BuildSummary>,
) -> Result<Action, Error> {
    let name = app.name_any();
    Api::<Service>::namespaced(ctx.client.clone(), namespace)
        .patch(
            &name,
            &apply(),
            &Patch::Apply(resources::service(&name, namespace, owner)),
        )
        .await?;
    let waking = waking_backends(ctx, app, namespace, 0).await?;
    apply_routing(
        ctx,
        namespace,
        &name,
        resources::routing(app, &name, namespace, host, owner, &ctx.config, &waking),
    )
    .await?;
    ensure_isolation(ctx, namespace).await?;

    let (phase, issue, message) = match latest_build.as_ref().map(|b| b.phase) {
        Some(BuildPhase::Failed) => (
            AppPhase::Failed,
            Some(AppIssue::BuildFailed),
            Some("the first build failed; see the build logs".to_string()),
        ),
        Some(_) => (AppPhase::Building, None, None),
        None => (
            AppPhase::Pending,
            None,
            Some("waiting for the first build".to_string()),
        ),
    };
    let status = AppStatus {
        phase: Some(phase),
        url: Some(ctx.config.url_for(host)),
        issue,
        message,
        observed_generation: app.metadata.generation,
        latest_build,
        ..Default::default()
    };
    Api::<App>::namespaced(ctx.client.clone(), namespace)
        .patch_status(
            &name,
            &apply(),
            &Patch::Apply(json!({
                "apiVersion": App::api_version(&()),
                "kind": App::kind(&()),
                "status": status,
            })),
        )
        .await?;
    Ok(Action::requeue(Duration::from_secs(15)))
}

/// ¿El tráfico de esta App debe ir al despertador? Sí si tiene autoSleep, está
/// encendida (ni en 0 ni suspendida) y no tiene réplicas listas: dormida o
/// despertando. Así quien la visita ve "despertando…" en vez de un error.
fn needs_waker(app: &App, ready: i32) -> bool {
    app.spec.auto_sleep
        && app.spec.replicas > 0
        && ready == 0
        && !app.annotations().contains_key(SUSPENDED_ANNOTATION)
}

/// Apps (esta y los destinos de sus rutas) cuyo tráfico va al despertador.
/// Si hay alguna, asegura el Service del despertador en el namespace.
async fn waking_backends(
    ctx: &Context,
    app: &App,
    namespace: &str,
    ready: i32,
) -> Result<HashSet<String>, Error> {
    let mut waking = HashSet::new();
    let Some(sleep) = &ctx.config.sleep else {
        return Ok(waking);
    };
    if needs_waker(app, ready) {
        waking.insert(app.name_any());
    }
    if !app.spec.routes.is_empty() {
        let apps = Api::<App>::namespaced(ctx.client.clone(), namespace);
        for target in apps.list(&ListParams::default()).await?.items {
            let target_ready = target.status.as_ref().map_or(0, |s| s.ready_replicas);
            let routed = app.spec.routes.iter().any(|r| r.app == target.name_any());
            if routed && needs_waker(&target, target_ready) {
                waking.insert(target.name_any());
            }
        }
    }
    if !waking.is_empty() {
        Api::<Service>::namespaced(ctx.client.clone(), namespace)
            .patch(
                resources::WAKER_SERVICE,
                &apply(),
                &Patch::Apply(resources::waker_service(namespace, sleep)),
            )
            .await?;
    }
    Ok(waking)
}

/// Aplica el Ingress principal y los de las rutas, y borra los de rutas que
/// ya no existen.
async fn apply_routing(
    ctx: &Context,
    namespace: &str,
    name: &str,
    routing: resources::Routing,
) -> Result<(), Error> {
    let ingresses = Api::<Ingress>::namespaced(ctx.client.clone(), namespace);
    ingresses
        .patch(name, &apply(), &Patch::Apply(&routing.main))
        .await?;

    let middlewares: Api<DynamicObject> = Api::namespaced_with(
        ctx.client.clone(),
        namespace,
        &resources::middleware_resource(),
    );
    let mut wanted_ingresses = HashSet::new();
    let mut wanted_middlewares = HashSet::new();
    for (ingress, middleware) in &routing.stripped {
        let mw_name = middleware.name_any();
        middlewares
            .patch(&mw_name, &apply(), &Patch::Apply(middleware))
            .await?;
        let ing_name = ingress.name_any();
        ingresses
            .patch(&ing_name, &apply(), &Patch::Apply(ingress))
            .await?;
        wanted_middlewares.insert(mw_name);
        wanted_ingresses.insert(ing_name);
    }

    // Limpieza: rutas que se quitaron o cambiaron de posición.
    let selector = ListParams::default().labels(&format!("{}={name}", resources::ROUTE_OF_LABEL));
    for old in ingresses.list(&selector).await?.items {
        let old_name = old.name_any();
        if !wanted_ingresses.contains(&old_name) {
            ingresses
                .delete(&old_name, &DeleteParams::default())
                .await?;
        }
    }
    if ctx.config.ingress_controller == "traefik" {
        for old in middlewares.list(&selector).await?.items {
            let old_name = old.name_any();
            if !wanted_middlewares.contains(&old_name) {
                middlewares
                    .delete(&old_name, &DeleteParams::default())
                    .await?;
            }
        }
    }
    Ok(())
}

// ---------- Databases ----------

async fn reconcile_database(db: Arc<Database>, ctx: Arc<Context>) -> Result<Action, Error> {
    let name = db.name_any();
    let namespace = db
        .namespace()
        .ok_or(Error::MissingField("metadata.namespace"))?;
    let owner = db
        .controller_owner_ref(&())
        .ok_or(Error::MissingField("metadata.uid"))?;
    let client = &ctx.client;

    // Credenciales: se crean una sola vez; la contraseña no cambia después.
    let secrets = Api::<Secret>::namespaced(client.clone(), &namespace);
    if secrets
        .get_opt(&database_secret_name(&name))
        .await?
        .is_none()
    {
        let secret = database::secret(&name, &namespace, &owner, &database::generate_password());
        match secrets.create(&PostParams::default(), &secret).await {
            Ok(_) => info!(database = %name, "credenciales creadas"),
            // Otra reconciliación la creó primero: está bien.
            Err(kube::Error::Api(status)) if status.code == 409 => {}
            Err(e) => return Err(e.into()),
        }
    }

    let sts = Api::<StatefulSet>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply(),
            &Patch::Apply(database::stateful_set(&db, &name, &namespace, &owner)),
        )
        .await?;
    Api::<Service>::namespaced(client.clone(), &namespace)
        .patch(
            &name,
            &apply(),
            &Patch::Apply(database::service(&name, &namespace, &owner)),
        )
        .await?;
    ensure_isolation(&ctx, &namespace).await?;

    let pods = pods_of(
        &ctx,
        &namespace,
        &format!(
            "{INSTANCE_LABEL}={name},{COMPONENT_LABEL}={}",
            database::DATABASE_COMPONENT
        ),
    )
    .await?;
    let diagnosis = diagnose::diagnose(&pods, POSTGRES_PORT, Timestamp::now());
    let ready = sts
        .status
        .as_ref()
        .and_then(|s| s.ready_replicas)
        .unwrap_or(0)
        >= 1;
    let suspended = db
        .annotations()
        .contains_key(paas_core::SUSPENDED_ANNOTATION);
    let (phase, issue, message) = match (diagnosis, ready) {
        _ if suspended => (DatabasePhase::Suspended, None, None),
        (Some(d), _) => (DatabasePhase::Failed, Some(d.issue), Some(d.detail)),
        (None, true) => (DatabasePhase::Ready, None, None),
        (None, false) => (DatabasePhase::Provisioning, None, None),
    };
    let status = DatabaseStatus {
        phase: Some(phase),
        host: Some(name.clone()),
        port: Some(POSTGRES_PORT),
        issue,
        message,
        observed_generation: db.metadata.generation,
    };
    Api::<Database>::namespaced(client.clone(), &namespace)
        .patch_status(
            &name,
            &apply(),
            &Patch::Apply(json!({
                "apiVersion": Database::api_version(&()),
                "kind": Database::kind(&()),
                "status": status,
            })),
        )
        .await?;

    let every = if phase == DatabasePhase::Ready {
        300
    } else {
        15
    };
    Ok(Action::requeue(Duration::from_secs(every)))
}

fn error_policy<K: ResourceExt>(obj: Arc<K>, error: &Error, _ctx: Arc<Context>) -> Action {
    warn!(name = %obj.name_any(), %error, "reintentando en 15s");
    Action::requeue(Duration::from_secs(15))
}
