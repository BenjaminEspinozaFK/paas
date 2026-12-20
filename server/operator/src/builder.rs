//! Traduce un `Build` a un Job de BuildKit (sin root) que clona el repo,
//! construye la imagen con el Dockerfile y la publica en el registry.
//!
//! Los Jobs corren en un namespace propio (`paas-builds`), no en el del
//! proyecto: BuildKit necesita seccomp/AppArmor sin confinar, algo que no se
//! permite en los namespaces de los usuarios.

use std::collections::BTreeMap;

use k8s_openapi::api::batch::v1::{Job, JobSpec};
use k8s_openapi::api::core::v1::{
    AppArmorProfile, Container, EmptyDirVolumeSource, EnvVar, EnvVarSource, PodSpec,
    PodTemplateSpec, ResourceRequirements, SeccompProfile, SecretKeySelector, SecurityContext,
    Volume, VolumeMount,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::ResourceExt;
use paas_core::{BUILD_APP_LABEL, Build, MANAGED_BY_LABEL, MANAGED_BY_VALUE};

use crate::config::Config;

/// Etiquetas que llevan del Job a su Build (que vive en otro namespace).
pub const BUILD_NAMESPACE_LABEL: &str = "paas.dev/build-namespace";
pub const BUILD_NAME_LABEL: &str = "paas.dev/build-name";
/// Clave del Secret con el token para clonar repos privados.
pub const GIT_TOKEN_KEY: &str = "GIT_AUTH_TOKEN";

/// Nombre del Job: corto y único (el uid del Build).
pub fn job_name(build: &Build) -> String {
    format!("b-{}", build.uid().unwrap_or_default())
}

/// Secret con el token de git de un build (se borra junto con el Job).
pub fn token_secret_name(build: &Build) -> String {
    format!("{}-git", job_name(build))
}

/// Contexto de BuildKit: `<repo>.git#<commit>[:<carpeta>]`.
pub fn git_context(build: &Build) -> String {
    let folder = build
        .spec
        .context
        .trim_matches('/')
        .trim_start_matches("./");
    let base = format!("{}.git#{}", build.spec.repo, build.spec.commit);
    if folder.is_empty() || folder == "." {
        base
    } else {
        format!("{base}:{folder}")
    }
}

fn labels(build: &Build) -> BTreeMap<String, String> {
    BTreeMap::from([
        (MANAGED_BY_LABEL.to_string(), MANAGED_BY_VALUE.to_string()),
        (
            BUILD_NAMESPACE_LABEL.to_string(),
            build.namespace().unwrap_or_default(),
        ),
        (BUILD_NAME_LABEL.to_string(), build.name_any()),
        (BUILD_APP_LABEL.to_string(), build.spec.app.clone()),
    ])
}

/// Job que ejecuta el build. Con `with_token`, BuildKit recibe el token de git
/// como *secreto de build*: no queda en los argumentos ni en la imagen.
pub fn job(build: &Build, config: &Config, with_token: bool) -> Job {
    let host = build
        .spec
        .repo
        .strip_prefix("https://")
        .and_then(|r| r.split('/').next())
        .unwrap_or_default();
    let mut output = format!("type=image,name={},push=true", build.spec.image);
    if config.registry_insecure {
        output.push_str(",registry.insecure=true");
    }
    let mut args = vec![
        "build".to_string(),
        "--frontend=dockerfile.v0".to_string(),
        format!("--opt=context={}", git_context(build)),
        format!("--opt=filename={}", build.spec.dockerfile),
        format!("--output={output}"),
    ];
    let mut env = vec![EnvVar {
        name: "BUILDKITD_FLAGS".to_string(),
        value: Some("--oci-worker-no-process-sandbox".to_string()),
        ..Default::default()
    }];
    if with_token {
        args.push(format!(
            "--secret=id={GIT_TOKEN_KEY}.{host},env={GIT_TOKEN_KEY}"
        ));
        env.push(EnvVar {
            name: GIT_TOKEN_KEY.to_string(),
            value_from: Some(EnvVarSource {
                secret_key_ref: Some(SecretKeySelector {
                    name: token_secret_name(build),
                    key: GIT_TOKEN_KEY.to_string(),
                    optional: None,
                }),
                ..Default::default()
            }),
            ..Default::default()
        });
    }

    let container = Container {
        name: "buildkit".to_string(),
        image: Some(config.buildkit_image.clone()),
        command: Some(vec!["buildctl-daemonless.sh".to_string()]),
        args: Some(args),
        env: Some(env),
        security_context: Some(SecurityContext {
            run_as_user: Some(1000),
            run_as_group: Some(1000),
            seccomp_profile: Some(SeccompProfile {
                type_: "Unconfined".to_string(),
                ..Default::default()
            }),
            app_armor_profile: Some(AppArmorProfile {
                type_: "Unconfined".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        // Un build no puede acaparar el nodo.
        resources: Some(ResourceRequirements {
            requests: Some(BTreeMap::from([
                ("cpu".to_string(), Quantity("250m".to_string())),
                ("memory".to_string(), Quantity("256Mi".to_string())),
            ])),
            limits: Some(BTreeMap::from([
                ("cpu".to_string(), Quantity("2".to_string())),
                ("memory".to_string(), Quantity("3Gi".to_string())),
            ])),
            ..Default::default()
        }),
        volume_mounts: Some(vec![VolumeMount {
            name: "buildkitd".to_string(),
            mount_path: "/home/user/.local/share/buildkit".to_string(),
            ..Default::default()
        }]),
        ..Default::default()
    };

    Job {
        metadata: ObjectMeta {
            name: Some(job_name(build)),
            namespace: Some(config.builds_namespace.clone()),
            labels: Some(labels(build)),
            ..Default::default()
        },
        spec: Some(JobSpec {
            // Un build fallido no se reintenta solo: el usuario ve el error y decide.
            backoff_limit: Some(0),
            // Máximo 30 minutos por build.
            active_deadline_seconds: Some(1800),
            // El Job (y sus logs) se borran 6 horas después de terminar.
            ttl_seconds_after_finished: Some(6 * 3600),
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(labels(build)),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    // No necesita hablar con Kubernetes: sin token de la cuenta de servicio.
                    automount_service_account_token: Some(false),
                    restart_policy: Some("Never".to_string()),
                    containers: vec![container],
                    volumes: Some(vec![Volume {
                        name: "buildkitd".to_string(),
                        empty_dir: Some(EmptyDirVolumeSource::default()),
                        ..Default::default()
                    }]),
                    ..Default::default()
                }),
            },
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_config;
    use paas_core::{BuildSpec, BuildTrigger};

    fn build(context: &str) -> Build {
        let mut b = Build::new(
            "web-0123456-ab12",
            BuildSpec {
                app: "web".into(),
                repo: "https://github.com/acme/shop".into(),
                branch: "main".into(),
                commit: "0123456789abcdef0123456789abcdef01234567".into(),
                context: context.into(),
                dockerfile: "Dockerfile".into(),
                image: "reg:5000/acme-shop/web:web-0123456-ab12".into(),
                trigger: BuildTrigger::Manual,
                message: None,
                author: None,
            },
        );
        b.metadata.namespace = Some("acme-shop".into());
        b.metadata.uid = Some("1111-2222".into());
        b
    }

    fn args(job: &Job) -> Vec<String> {
        job.spec
            .as_ref()
            .unwrap()
            .template
            .spec
            .as_ref()
            .unwrap()
            .containers[0]
            .args
            .clone()
            .unwrap()
    }

    #[test]
    fn builds_the_exact_commit_and_folder() {
        assert_eq!(
            git_context(&build("server")),
            "https://github.com/acme/shop.git#0123456789abcdef0123456789abcdef01234567:server"
        );
        assert_eq!(
            git_context(&build(".")),
            "https://github.com/acme/shop.git#0123456789abcdef0123456789abcdef01234567"
        );
        assert!(git_context(&build("./api/")).ends_with(":api"));
    }

    #[test]
    fn job_pushes_to_registry_and_links_back_to_build() {
        let job = job(&build("server"), &test_config(), false);
        assert_eq!(job.metadata.name.as_deref(), Some("b-1111-2222"));
        assert_eq!(job.metadata.namespace.as_deref(), Some("paas-builds"));
        let labels = job.metadata.labels.as_ref().unwrap();
        assert_eq!(labels[BUILD_NAMESPACE_LABEL], "acme-shop");
        assert_eq!(labels[BUILD_NAME_LABEL], "web-0123456-ab12");
        let args = args(&job);
        assert!(args.contains(
            &"--output=type=image,name=reg:5000/acme-shop/web:web-0123456-ab12,push=true,registry.insecure=true"
                .to_string()
        ));
        assert!(!args.iter().any(|a| a.starts_with("--secret")));
        assert_eq!(job.spec.unwrap().backoff_limit, Some(0));
    }

    #[test]
    fn token_is_passed_as_build_secret_not_as_argument() {
        let job = job(&build("."), &test_config(), true);
        let args = args(&job);
        assert!(
            args.contains(&"--secret=id=GIT_AUTH_TOKEN.github.com,env=GIT_AUTH_TOKEN".to_string())
        );
        let container = &job.spec.unwrap().template.spec.unwrap().containers[0];
        let token = container
            .env
            .as_ref()
            .unwrap()
            .iter()
            .find(|e| e.name == GIT_TOKEN_KEY)
            .unwrap();
        assert!(
            token.value.is_none(),
            "el token viene de un Secret, no escrito en el Job"
        );
        assert_eq!(
            token
                .value_from
                .as_ref()
                .unwrap()
                .secret_key_ref
                .as_ref()
                .unwrap()
                .name,
            "b-1111-2222-git"
        );
    }
}
