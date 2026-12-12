//! Builds desde Git: historial, "Desplegar ahora", logs y webhook de GitHub.

use futures::StreamExt;
use futures::stream::BoxStream;
use hmac::{Hmac, Mac};
use kube::ResourceExt;
use paas_core::git::{self, GitError};
use paas_core::{App, BuildRequest, BuildTrigger, SUSPENDED_ANNOTATION, github, new_build};
use serde::Deserialize;
use sha2::Sha256;
use tracing::info;

use crate::cluster;
use crate::cluster::builds::BuildLog;
use crate::domain::{BuildEvent, BuildView, Role, User, validate};
use crate::error::{AppError, AppResult};
use crate::services::apps::target;
use crate::state::AppState;

fn app_name(name: &str) -> AppResult<()> {
    validate::slug("name", name, 40).map_err(|_| AppError::NotFound("app"))
}

fn suffix() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..4].to_string()
}

/// Commit en la punta de la rama de la App (con token si el repo es privado).
async fn branch_head(state: &AppState, app: &App) -> AppResult<(String, Option<String>)> {
    let source = app.spec.source.as_ref().ok_or_else(|| {
        AppError::BadRequest("this app uses a fixed image, not a git repository".into())
    })?;
    let token = github::token_for_repo(state.github.as_deref(), &state.http, &source.repo)
        .await
        .map_err(|e| AppError::BadRequest(format!("GitHub App: {e}")))?;
    let commit = git::resolve_branch(&state.http, &source.repo, &source.branch, token.as_deref())
        .await
        .map_err(|e| match e {
            GitError::NotFound => AppError::validation(
                "repo",
                "repository not found or private (install the GitHub App to use private repos)",
            ),
            GitError::BranchNotFound(b) => {
                AppError::validation("branch", format!("branch {b} does not exist"))
            }
            other => AppError::Internal(anyhow::anyhow!(other)),
        })?;
    Ok((commit, token))
}

/// Crea un build para `commit` (con mensaje y autor si son de GitHub).
async fn create_build(
    state: &AppState,
    app: &App,
    commit: &str,
    trigger: BuildTrigger,
    known: Option<(String, String)>,
    token: Option<&str>,
) -> AppResult<BuildView> {
    let repo = app
        .spec
        .source
        .as_ref()
        .map(|s| s.repo.clone())
        .unwrap_or_default();
    let info = match (known, git::github_repo(&repo)) {
        (Some(info), _) => Some(info),
        (None, Some((owner, name))) => {
            git::github_commit_info(&state.http, &owner, &name, commit, token).await
        }
        (None, None) => None,
    };
    let (message, author) = info.unzip();
    let build = new_build(
        app,
        BuildRequest {
            commit,
            trigger,
            message,
            author,
            registry: &state.config.registry,
            suffix: &suffix(),
        },
    )
    .ok_or_else(|| AppError::BadRequest("this app is not built from git".into()))?;
    let namespace = app.namespace().unwrap_or_default();
    let created = cluster::builds::create(&state.kube, &namespace, &build).await?;
    info!(app = %app.name_any(), commit = %&commit[..7.min(commit.len())], ?trigger, "build creado");
    Ok(BuildView::from(&created))
}

pub async fn list(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    app: &str,
) -> AppResult<Vec<BuildView>> {
    app_name(app)?;
    let t = target(state, user, org, project, Role::Viewer).await?;
    Ok(
        cluster::builds::list_for_app(&state.kube, &t.namespace, app)
            .await?
            .iter()
            .map(BuildView::from)
            .collect(),
    )
}

/// "Desplegar ahora": construye la punta de la rama.
pub async fn deploy(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    name: &str,
) -> AppResult<BuildView> {
    app_name(name)?;
    let t = target(state, user, org, project, Role::Developer).await?;
    t.ensure_active()?;
    let app = cluster::apps::get(&state.kube, &t.namespace, name)
        .await
        .map_err(|e| AppError::from(e).not_found_as("app"))?;
    let (commit, token) = branch_head(state, &app).await?;
    let running = cluster::builds::list_for_app(&state.kube, &t.namespace, name)
        .await?
        .into_iter()
        .any(|b| {
            b.spec.commit == commit
                && !b
                    .status
                    .as_ref()
                    .and_then(|s| s.phase)
                    .is_some_and(paas_core::BuildPhase::is_finished)
        });
    if running {
        return Err(AppError::Conflict(format!(
            "commit {} is already being built",
            &commit[..7]
        )));
    }
    create_build(
        state,
        &app,
        &commit,
        BuildTrigger::Manual,
        None,
        token.as_deref(),
    )
    .await
}

/// Logs de un build de la App (sigue el build en curso hasta que termina).
pub async fn logs(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    app: &str,
    build: &str,
) -> AppResult<BoxStream<'static, BuildLog>> {
    app_name(app)?;
    validate::slug("build", build, 63).map_err(|_| AppError::NotFound("build"))?;
    let t = target(state, user, org, project, Role::Viewer).await?;
    let found = cluster::builds::get(&state.kube, &t.namespace, build)
        .await?
        .filter(|b| b.spec.app == app)
        .ok_or(AppError::NotFound("build"))?;
    Ok(cluster::builds::logs(
        &state.kube,
        &state.config.builds_namespace,
        &t.namespace,
        &found.name_any(),
    ))
}

/// Cambios en vivo de los builds del proyecto.
pub async fn watch(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
) -> AppResult<BoxStream<'static, BuildEvent>> {
    let t = target(state, user, org, project, Role::Viewer).await?;
    Ok(cluster::builds::watch(&state.kube, &t.namespace).boxed())
}

// ---------- Webhook de GitHub ----------

/// Resultado de procesar un webhook.
pub struct WebhookOutcome {
    pub builds: usize,
}

/// Verifica la firma `X-Hub-Signature-256: sha256=<hex>` (HMAC-SHA256 del cuerpo).
/// La comparación es en tiempo constante.
pub fn verify_signature(secret: &str, body: &[u8], header: Option<&str>) -> bool {
    let Some(hex) = header.and_then(|h| h.strip_prefix("sha256=")) else {
        return false;
    };
    let Some(expected) = decode_hex(hex) else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(body);
    mac.verify_slice(&expected).is_ok()
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

#[derive(Deserialize)]
struct PushEvent {
    #[serde(rename = "ref")]
    git_ref: String,
    after: String,
    #[serde(default)]
    deleted: bool,
    repository: Repository,
    head_commit: Option<HeadCommit>,
}

#[derive(Deserialize)]
struct Repository {
    html_url: String,
}

#[derive(Deserialize)]
struct HeadCommit {
    message: String,
    author: Author,
}

#[derive(Deserialize)]
struct Author {
    name: String,
}

/// Procesa un webhook de GitHub. Con `push` a una rama, construye las Apps con
/// autodeploy que siguen ese repo y esa rama (en cualquier proyecto).
pub async fn github_webhook(
    state: &AppState,
    event: Option<&str>,
    signature: Option<&str>,
    body: &[u8],
) -> AppResult<WebhookOutcome> {
    // Sin secreto configurado, el endpoint no existe.
    let secret = state
        .config
        .github_webhook_secret
        .as_deref()
        .ok_or(AppError::NotFound("route"))?;
    if !verify_signature(secret, body, signature) {
        return Err(AppError::Unauthorized);
    }
    if event != Some("push") {
        // `ping` (al crear el webhook) y otros eventos: aceptados, sin acción.
        return Ok(WebhookOutcome { builds: 0 });
    }
    let push: PushEvent = serde_json::from_slice(body)
        .map_err(|e| AppError::BadRequest(format!("invalid push event: {e}")))?;
    let Some(branch) = push.git_ref.strip_prefix("refs/heads/") else {
        return Ok(WebhookOutcome { builds: 0 }); // tags
    };
    if push.deleted || push.after.bytes().all(|b| b == b'0') {
        return Ok(WebhookOutcome { builds: 0 }); // rama borrada
    }
    let repo = git::normalize_repo_url(&push.repository.html_url)
        .map_err(|e| AppError::BadRequest(e.to_string()))?;
    let known = push.head_commit.map(|c| {
        (
            c.message.lines().next().unwrap_or_default().to_string(),
            c.author.name,
        )
    });

    let mut builds = 0;
    for app in cluster::apps::list_all(&state.kube).await? {
        let follows = app.spec.source.as_ref().is_some_and(|s| {
            s.auto_deploy && s.branch == branch && s.repo.eq_ignore_ascii_case(&repo)
        });
        // Un proyecto vencido no construye (quedaría suspendido igual).
        if !follows || app.annotations().contains_key(SUSPENDED_ANNOTATION) {
            continue;
        }
        let namespace = app.namespace().unwrap_or_default();
        let already = cluster::builds::list_for_app(&state.kube, &namespace, &app.name_any())
            .await?
            .iter()
            .any(|b| b.spec.commit == push.after);
        if !already {
            create_build(
                state,
                &app,
                &push.after,
                BuildTrigger::Push,
                known.clone(),
                None,
            )
            .await?;
            builds += 1;
        }
    }
    Ok(WebhookOutcome { builds })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(secret: &str, body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        let bytes = mac.finalize().into_bytes();
        format!(
            "sha256={}",
            bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()
        )
    }

    #[test]
    fn accepts_only_valid_signatures() {
        let body = br#"{"ref":"refs/heads/main"}"#;
        let good = sign("s3cret", body);
        assert!(verify_signature("s3cret", body, Some(&good)));
        assert!(!verify_signature("otro", body, Some(&good)), "otro secreto");
        assert!(
            !verify_signature("s3cret", b"{}", Some(&good)),
            "cuerpo alterado"
        );
        assert!(!verify_signature("s3cret", body, None), "sin firma");
        assert!(
            !verify_signature("s3cret", body, Some("sha1=abc")),
            "algoritmo viejo"
        );
        assert!(
            !verify_signature("s3cret", body, Some("sha256=zz")),
            "hex inválido"
        );
    }

    #[test]
    fn parses_github_push_events() {
        let body = r#"{
            "ref": "refs/heads/main",
            "after": "0123456789abcdef0123456789abcdef01234567",
            "deleted": false,
            "repository": { "html_url": "https://github.com/Acme/Shop", "name": "Shop" },
            "head_commit": { "message": "fix: algo\n\ndetalle", "author": { "name": "Ana" } },
            "pusher": { "name": "ana" }
        }"#;
        let push: PushEvent = serde_json::from_str(body).unwrap();
        assert_eq!(push.git_ref.strip_prefix("refs/heads/"), Some("main"));
        assert_eq!(push.head_commit.unwrap().author.name, "Ana");
    }
}
