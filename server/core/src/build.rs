//! El recurso `Build`: construir la imagen de una App a partir de un commit.
//!
//! Lo crean la API (botón "Desplegar", webhook de GitHub) o el operator
//! (revisión periódica de la rama). El operator lo ejecuta como un Job de
//! BuildKit y, si termina bien, actualiza la imagen de la App.

use kube::{CustomResource, Resource, ResourceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{App, MANAGED_BY_LABEL, MANAGED_BY_VALUE};

/// Registry interno por defecto: el del chart instalado como `paas` en `paas-system`.
pub const DEFAULT_REGISTRY: &str = "paas-registry.paas-system.svc.cluster.local:5000";

/// Etiqueta que relaciona Builds (y sus Jobs) con su App.
pub const BUILD_APP_LABEL: &str = "paas.dev/app";
/// Cuántos Builds se conservan por App (los más antiguos se borran).
pub const BUILDS_TO_KEEP: usize = 10;

#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
#[kube(
    group = "paas.dev",
    version = "v1alpha1",
    kind = "Build",
    plural = "builds",
    shortname = "pbuild",
    namespaced,
    status = "BuildStatus",
    printcolumn = r#"{"name":"App","type":"string","jsonPath":".spec.app"}"#,
    printcolumn = r#"{"name":"Commit","type":"string","jsonPath":".spec.commit"}"#,
    printcolumn = r#"{"name":"Phase","type":"string","jsonPath":".status.phase"}"#,
    printcolumn = r#"{"name":"Age","type":"date","jsonPath":".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct BuildSpec {
    /// App del mismo namespace que recibe la imagen.
    pub app: String,
    pub repo: String,
    pub branch: String,
    /// Commit completo (40 caracteres) que se construye.
    pub commit: String,
    pub context: String,
    pub dockerfile: String,
    /// Imagen de destino (registry/namespace/app:tag).
    pub image: String,
    pub trigger: BuildTrigger,
    /// Mensaje del commit, si se conoce.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
}

/// Qué originó el build.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
pub enum BuildTrigger {
    /// Botón "Desplegar ahora" o creación de la App.
    Manual,
    /// Webhook `push` de GitHub.
    Push,
    /// El operator detectó un commit nuevo revisando la rama.
    Poll,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuildStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<BuildPhase>,
    /// RFC 3339.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Job que ejecuta el build (en el namespace de builds).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
pub enum BuildPhase {
    Pending,
    Running,
    Succeeded,
    Failed,
}

impl BuildPhase {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed)
    }
}

/// Nombre de un Build: `<app>-<commit corto>-<sufijo>`, válido en Kubernetes.
pub fn build_name(app: &str, commit: &str, suffix: &str) -> String {
    let short: String = commit.chars().take(7).collect();
    format!("{app}-{short}-{suffix}")
}

/// Quién y por qué pide un build.
pub struct BuildRequest<'a> {
    pub commit: &'a str,
    pub trigger: BuildTrigger,
    pub message: Option<String>,
    pub author: Option<String>,
    /// Registry donde se publica la imagen.
    pub registry: &'a str,
    /// Sufijo aleatorio que hace único el nombre (y la etiqueta de la imagen).
    pub suffix: &'a str,
}

/// Build para el commit pedido de una App que se construye desde Git.
/// `None` si la App no tiene `source` o todavía no existe en el cluster.
pub fn new_build(app: &App, req: BuildRequest<'_>) -> Option<Build> {
    let source = app.spec.source.as_ref()?;
    let app_name = app.name_any();
    let namespace = app.namespace()?;
    let name = build_name(&app_name, req.commit, req.suffix);
    let mut build = Build::new(
        &name,
        BuildSpec {
            app: app_name.clone(),
            repo: source.repo.clone(),
            branch: source.branch.clone(),
            commit: req.commit.to_string(),
            context: source.context.clone(),
            dockerfile: source.dockerfile.clone(),
            // Etiqueta única por build: nunca se reutiliza una imagen vieja en caché.
            image: format!("{}/{namespace}/{app_name}:{name}", req.registry),
            trigger: req.trigger,
            message: req.message,
            author: req.author,
        },
    );
    build.metadata.namespace = Some(namespace);
    build.metadata.labels = Some(
        [
            (BUILD_APP_LABEL.to_string(), app_name),
            (MANAGED_BY_LABEL.to_string(), MANAGED_BY_VALUE.to_string()),
        ]
        .into(),
    );
    // Al borrar la App se borran sus Builds.
    build.metadata.owner_references = Some(vec![app.controller_owner_ref(&())?]);
    Some(build)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppSpec, GitSource};

    fn app() -> App {
        let mut app = App::new(
            "web",
            AppSpec {
                image: String::new(),
                source: Some(GitSource {
                    repo: "https://github.com/acme/shop".into(),
                    branch: "main".into(),
                    context: "web".into(),
                    dockerfile: "Dockerfile".into(),
                    auto_deploy: true,
                }),
                port: 8080,
                replicas: 1,
                env: vec![],
                host: None,
                database: None,
                routes: vec![],
                auto_sleep: false,
                restarted_at: None,
            },
        );
        app.metadata.namespace = Some("acme-shop".into());
        app.metadata.uid = Some("uid-1".into());
        app
    }

    #[test]
    fn builds_target_a_unique_image_in_the_registry() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let build = new_build(
            &app(),
            BuildRequest {
                commit,
                trigger: BuildTrigger::Manual,
                message: None,
                author: None,
                registry: "reg:5000",
                suffix: "x1y2",
            },
        )
        .unwrap();
        assert_eq!(build.name_any(), "web-0123456-x1y2");
        assert_eq!(build.spec.image, "reg:5000/acme-shop/web:web-0123456-x1y2");
        assert_eq!(build.spec.context, "web");
        assert_eq!(build.labels()[BUILD_APP_LABEL], "web");
        assert_eq!(build.owner_references()[0].uid, "uid-1");
    }

    #[test]
    fn apps_without_source_do_not_build() {
        let mut a = app();
        a.spec.source = None;
        let req = BuildRequest {
            commit: "c",
            trigger: BuildTrigger::Manual,
            message: None,
            author: None,
            registry: "r",
            suffix: "s",
        };
        assert!(new_build(&a, req).is_none());
    }
}
