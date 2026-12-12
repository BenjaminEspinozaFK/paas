//! Builds desde Git: crea los `Build` que hacen falta, los ejecuta como Jobs
//! de BuildKit y, cuando uno termina bien, actualiza la imagen de su App.
//!
//! Flujo completo:
//!
//! ```text
//! App con source ──(sin builds / commit nuevo en la rama)──► Build
//! Build ──► Job de BuildKit en paas-builds ──► imagen en el registry
//! Job terminado ──► status del Build ──► si es el más nuevo: App.spec.image
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use k8s_openapi::api::batch::v1::Job;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{DeleteParams, ListParams, Patch, PatchParams, PostParams};
use kube::runtime::controller::Action;
use kube::runtime::reflector::ObjectRef;
use kube::{Api, Resource, ResourceExt};
use paas_core::git::{self, GitError};
use paas_core::github;
use paas_core::{
    App, BUILD_APP_LABEL, BUILDS_TO_KEEP, Build, BuildPhase, BuildRequest, BuildStatus,
    BuildSummary, BuildTrigger, FIELD_MANAGER, new_build,
};
use rand::Rng;
use rand::distr::Alphanumeric;
use serde_json::json;
use tracing::{info, warn};

use crate::builder::{self, BUILD_NAME_LABEL, BUILD_NAMESPACE_LABEL, GIT_TOKEN_KEY};
use crate::controller::{Context, Error};

/// Builds de una App, del más nuevo al más antiguo.
pub async fn list_builds(ctx: &Context, namespace: &str, app: &str) -> Result<Vec<Build>, Error> {
    let mut builds = Api::<Build>::namespaced(ctx.client.clone(), namespace)
        .list(&ListParams::default().labels(&format!("{BUILD_APP_LABEL}={app}")))
        .await?
        .items;
    builds.sort_by_key(|b| std::cmp::Reverse(b.metadata.creation_timestamp.as_ref().map(|t| t.0)));
    Ok(builds)
}

pub fn summary(build: &Build) -> BuildSummary {
    BuildSummary {
        name: build.name_any(),
        commit: build.spec.commit.clone(),
        phase: build
            .status
            .as_ref()
            .and_then(|s| s.phase)
            .unwrap_or(BuildPhase::Pending),
    }
}

fn random_suffix() -> String {
    rand::rng()
        .sample_iter(&Alphanumeric)
        .take(4)
        .map(|c| char::from(c).to_ascii_lowercase())
        .collect()
}

/// Crea el build que haga falta para una App que se construye desde Git:
/// - el primero, si todavía no tiene ninguno;
/// - uno nuevo, si tiene autodeploy y la rama avanzó (revisión periódica).
///
/// Devuelve el Build creado, si hubo uno. Los errores de red no detienen la
/// reconciliación: se registran y se reintenta en la siguiente revisión.
pub async fn ensure_source_builds(ctx: &Context, app: &App, builds: &[Build]) -> Option<Build> {
    let source = app.spec.source.as_ref()?;
    // Un proyecto vencido no construye: gastaría CPU para una App apagada.
    if app
        .annotations()
        .contains_key(paas_core::SUSPENDED_ANNOTATION)
    {
        return None;
    }
    let first = builds.is_empty();
    let poll = source.auto_deploy && ctx.config.git_poll_seconds > 0;
    if !first && !poll {
        return None;
    }
    // Sin abusar del servidor git: como mucho una consulta por intervalo y App.
    let key = format!("{}/{}", app.namespace().unwrap_or_default(), app.name_any());
    let interval = Duration::from_secs(ctx.config.git_poll_seconds.max(30));
    {
        let mut last = ctx.last_poll.lock().await;
        if !first && last.get(&key).is_some_and(|t| t.elapsed() < interval) {
            return None;
        }
        last.insert(key, Instant::now());
    }

    let token =
        match github::token_for_repo(ctx.config.github.as_deref(), &ctx.http, &source.repo).await {
            Ok(token) => token,
            Err(e) => {
                warn!(app = %app.name_any(), error = %e, "no se pudo obtener token de GitHub");
                None
            }
        };
    let commit = match git::resolve_branch(
        &ctx.http,
        &source.repo,
        &source.branch,
        token.as_deref(),
    )
    .await
    {
        Ok(commit) => commit,
        Err(e @ (GitError::NotFound | GitError::BranchNotFound(_) | GitError::InvalidUrl(_))) => {
            warn!(app = %app.name_any(), error = %e, "no se puede leer la rama");
            return None;
        }
        Err(e) => {
            warn!(app = %app.name_any(), error = %e, "error consultando el repo");
            return None;
        }
    };
    if builds.iter().any(|b| b.spec.commit == commit) {
        return None;
    }

    let (message, author) = match git::github_repo(&source.repo) {
        Some((owner, repo)) => {
            git::github_commit_info(&ctx.http, &owner, &repo, &commit, token.as_deref())
                .await
                .unzip()
        }
        None => (None, None),
    };
    let build = new_build(
        app,
        BuildRequest {
            commit: &commit,
            trigger: if first {
                BuildTrigger::Manual
            } else {
                BuildTrigger::Poll
            },
            message,
            author,
            registry: &ctx.config.registry,
            suffix: &random_suffix(),
        },
    )?;
    let namespace = app.namespace()?;
    match Api::<Build>::namespaced(ctx.client.clone(), &namespace)
        .create(&PostParams::default(), &build)
        .await
    {
        Ok(created) => {
            info!(app = %app.name_any(), commit = %&commit[..7], "build creado");
            Some(created)
        }
        Err(e) => {
            warn!(app = %app.name_any(), error = %e, "no se pudo crear el build");
            None
        }
    }
}

// ---------- Ejecución de un Build ----------

/// Build al que pertenece un Job (por sus etiquetas).
pub fn build_of_job(job: Job) -> Option<ObjectRef<Build>> {
    let labels = job.labels();
    Some(ObjectRef::new(labels.get(BUILD_NAME_LABEL)?).within(labels.get(BUILD_NAMESPACE_LABEL)?))
}

/// App a la que pertenece un Build (para refrescar su estado cuando cambia).
pub fn app_of_build(build: Build) -> Option<ObjectRef<App>> {
    Some(ObjectRef::new(&build.spec.app).within(&build.namespace()?))
}

/// Fase, mensaje e inicio/fin a partir del estado del Job.
fn job_progress(job: &Job) -> (BuildPhase, Option<String>, Option<String>, Option<String>) {
    let st = job.status.clone().unwrap_or_default();
    let started = st.start_time.map(|t| t.0.to_string());
    let finished = st.completion_time.map(|t| t.0.to_string());
    let failed_condition = st
        .conditions
        .unwrap_or_default()
        .into_iter()
        .find(|c| c.type_ == "Failed" && c.status == "True");
    if st.succeeded.unwrap_or(0) > 0 {
        (BuildPhase::Succeeded, None, started, finished)
    } else if let Some(cond) = failed_condition {
        let finished = cond.last_transition_time.map(|t| t.0.to_string());
        let message = match cond.reason.as_deref() {
            Some("DeadlineExceeded") => Some("the build took more than 30 minutes".to_string()),
            _ => Some("the build failed; see its logs".to_string()),
        };
        (BuildPhase::Failed, message, started, finished)
    } else if st.active.unwrap_or(0) > 0 {
        (BuildPhase::Running, None, started, None)
    } else {
        (BuildPhase::Pending, None, started, None)
    }
}

async fn set_status(ctx: &Context, build: &Build, status: BuildStatus) -> Result<(), Error> {
    Api::<Build>::namespaced(ctx.client.clone(), &build.namespace().unwrap_or_default())
        .patch_status(
            &build.name_any(),
            &PatchParams::apply(FIELD_MANAGER).force(),
            &Patch::Apply(json!({
                "apiVersion": Build::api_version(&()),
                "kind": Build::kind(&()),
                "status": status,
            })),
        )
        .await?;
    Ok(())
}

/// Crea el Job (y, para repos privados de GitHub, el Secret con el token).
async fn start_job(ctx: &Context, build: &Build) -> Result<(), String> {
    let jobs = Api::<Job>::namespaced(ctx.client.clone(), &ctx.config.builds_namespace);
    let secrets = Api::<Secret>::namespaced(ctx.client.clone(), &ctx.config.builds_namespace);
    let token =
        github::token_for_repo(ctx.config.github.as_deref(), &ctx.http, &build.spec.repo).await?;

    let secret_name = builder::token_secret_name(build);
    if let Some(token) = &token {
        let secret = Secret {
            metadata: ObjectMeta {
                name: Some(secret_name.clone()),
                namespace: Some(ctx.config.builds_namespace.clone()),
                ..Default::default()
            },
            string_data: Some([(GIT_TOKEN_KEY.to_string(), token.clone())].into()),
            ..Default::default()
        };
        secrets
            .create(&PostParams::default(), &secret)
            .await
            .map_err(|e| e.to_string())?;
    }
    let job = jobs
        .create(
            &PostParams::default(),
            &builder::job(build, &ctx.config, token.is_some()),
        )
        .await
        .map_err(|e| e.to_string())?;
    // El Secret pasa a ser del Job: se borra con él (6 h después del build).
    if token.is_some()
        && let Some(uid) = job.uid()
    {
        let owner = OwnerReference {
            api_version: "batch/v1".into(),
            kind: "Job".into(),
            name: job.name_any(),
            uid,
            ..Default::default()
        };
        let _ = secrets
            .patch(
                &secret_name,
                &PatchParams::default(),
                &Patch::Merge(json!({ "metadata": { "ownerReferences": [owner] } })),
            )
            .await;
    }
    Ok(())
}

pub async fn reconcile_build(build: Arc<Build>, ctx: Arc<Context>) -> Result<Action, Error> {
    let namespace = build
        .namespace()
        .ok_or(Error::MissingField("metadata.namespace"))?;
    let current = build.status.as_ref().and_then(|s| s.phase);
    if current.is_some_and(BuildPhase::is_finished) {
        prune(&ctx, &namespace, &build.spec.app).await?;
        return Ok(Action::await_change());
    }

    let job_name = builder::job_name(&build);
    let jobs = Api::<Job>::namespaced(ctx.client.clone(), &ctx.config.builds_namespace);
    let Some(job) = jobs.get_opt(&job_name).await? else {
        if let Err(message) = start_job(&ctx, &build).await {
            warn!(build = %build.name_any(), error = %message, "no se pudo iniciar el build");
            set_status(
                &ctx,
                &build,
                BuildStatus {
                    phase: Some(BuildPhase::Failed),
                    message: Some(message),
                    ..Default::default()
                },
            )
            .await?;
            return Ok(Action::await_change());
        }
        set_status(
            &ctx,
            &build,
            BuildStatus {
                phase: Some(BuildPhase::Pending),
                job: Some(job_name),
                ..Default::default()
            },
        )
        .await?;
        return Ok(Action::requeue(Duration::from_secs(5)));
    };

    let (phase, message, started_at, finished_at) = job_progress(&job);
    set_status(
        &ctx,
        &build,
        BuildStatus {
            phase: Some(phase),
            started_at,
            finished_at,
            message,
            job: Some(job_name),
        },
    )
    .await?;
    if phase == BuildPhase::Succeeded {
        promote(&ctx, &build).await?;
    }
    if phase.is_finished() {
        info!(build = %build.name_any(), ?phase, "build terminado");
        prune(&ctx, &namespace, &build.spec.app).await?;
        return Ok(Action::await_change());
    }
    // Los cambios del Job ya disparan reconciliaciones; esto es una red de seguridad.
    Ok(Action::requeue(Duration::from_secs(30)))
}

/// Pone la imagen del build en la App, si es el build exitoso más nuevo
/// (un build viejo que termina tarde no pisa a uno más reciente).
async fn promote(ctx: &Context, build: &Build) -> Result<(), Error> {
    let namespace = build.namespace().unwrap_or_default();
    let builds = list_builds(ctx, &namespace, &build.spec.app).await?;
    let newest_ok = builds.iter().find(|b| {
        b.uid() == build.uid()
            || b.status.as_ref().and_then(|s| s.phase) == Some(BuildPhase::Succeeded)
    });
    if newest_ok.and_then(|b| b.uid()) != build.uid() {
        return Ok(());
    }
    let apps = Api::<App>::namespaced(ctx.client.clone(), &namespace);
    if let Some(app) = apps.get_opt(&build.spec.app).await?
        && app.spec.image != build.spec.image
    {
        apps.patch(
            &build.spec.app,
            &PatchParams::default(),
            &Patch::Merge(json!({ "spec": { "image": build.spec.image } })),
        )
        .await?;
        info!(app = %build.spec.app, image = %build.spec.image, "imagen actualizada");
    }
    Ok(())
}

/// Conserva los últimos `BUILDS_TO_KEEP` builds terminados de una App.
async fn prune(ctx: &Context, namespace: &str, app: &str) -> Result<(), Error> {
    let api = Api::<Build>::namespaced(ctx.client.clone(), namespace);
    for old in list_builds(ctx, namespace, app)
        .await?
        .iter()
        .skip(BUILDS_TO_KEEP)
    {
        let finished = old
            .status
            .as_ref()
            .and_then(|s| s.phase)
            .is_some_and(BuildPhase::is_finished);
        if finished {
            api.delete(&old.name_any(), &DeleteParams::default())
                .await?;
        }
    }
    Ok(())
}
