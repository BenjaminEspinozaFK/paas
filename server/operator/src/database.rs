//! Traduce un `Database` a recursos de Kubernetes: Secret con credenciales,
//! StatefulSet de Postgres con volumen persistente y Service en el puerto 5432.
//!
//! Igual que `resources`, son funciones puras (salvo `generate_password`).

use std::collections::BTreeMap;

use k8s_openapi::api::apps::v1::{
    StatefulSet, StatefulSetPersistentVolumeClaimRetentionPolicy, StatefulSetSpec,
};
use k8s_openapi::api::core::v1::{
    Container, ContainerPort, EnvVar, ExecAction, PersistentVolumeClaim, PersistentVolumeClaimSpec,
    PodSpec, PodTemplateSpec, Probe, ResourceRequirements, Secret, Service, ServicePort,
    ServiceSpec, VolumeMount, VolumeResourceRequirements,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use paas_core::{
    COMPONENT_LABEL, Database, POSTGRES_DB, POSTGRES_PORT, POSTGRES_USER, database_secret_name,
    selector_labels,
};
use rand::Rng;
use rand::distr::Alphanumeric;

/// Valor de `app.kubernetes.io/component` en los recursos de una base.
pub const DATABASE_COMPONENT: &str = "database";
/// Carpeta de datos de Postgres dentro del volumen (Postgres no acepta usar
/// directamente la raíz de un volumen, que puede traer `lost+found`).
const PGDATA: &str = "/var/lib/postgresql/data/pgdata";
const DATA_MOUNT: &str = "/var/lib/postgresql/data";

/// Etiquetas de los recursos de una base (también selector del StatefulSet).
pub fn labels(name: &str) -> BTreeMap<String, String> {
    let mut labels = selector_labels(name);
    labels.insert(COMPONENT_LABEL.to_string(), DATABASE_COMPONENT.to_string());
    labels
}

fn metadata(name: &str, namespace: &str, owner: &OwnerReference) -> ObjectMeta {
    ObjectMeta {
        name: Some(name.to_string()),
        namespace: Some(namespace.to_string()),
        labels: Some(labels(name)),
        owner_references: Some(vec![owner.clone()]),
        ..Default::default()
    }
}

/// Contraseña aleatoria de 32 caracteres alfanuméricos (segura dentro de una URL).
pub fn generate_password() -> String {
    rand::rng()
        .sample_iter(&Alphanumeric)
        .take(32)
        .map(char::from)
        .collect()
}

/// Secret con las credenciales. Se crea una sola vez: la contraseña no se
/// regenera en cada reconciliación.
pub fn secret(name: &str, namespace: &str, owner: &OwnerReference, password: &str) -> Secret {
    let host = name;
    let data = BTreeMap::from([
        // Para el contenedor de Postgres.
        ("POSTGRES_USER".to_string(), POSTGRES_USER.to_string()),
        ("POSTGRES_PASSWORD".to_string(), password.to_string()),
        ("POSTGRES_DB".to_string(), POSTGRES_DB.to_string()),
        // Para las Apps conectadas.
        (
            "DATABASE_URL".to_string(),
            format!("postgres://{POSTGRES_USER}:{password}@{host}:{POSTGRES_PORT}/{POSTGRES_DB}"),
        ),
        ("PGHOST".to_string(), host.to_string()),
        ("PGPORT".to_string(), POSTGRES_PORT.to_string()),
        ("PGUSER".to_string(), POSTGRES_USER.to_string()),
        ("PGPASSWORD".to_string(), password.to_string()),
        ("PGDATABASE".to_string(), POSTGRES_DB.to_string()),
    ]);
    Secret {
        metadata: metadata(&database_secret_name(name), namespace, owner),
        string_data: Some(data),
        ..Default::default()
    }
}

fn from_secret(env: &str, secret: &str) -> EnvVar {
    EnvVar {
        name: env.to_string(),
        value_from: Some(k8s_openapi::api::core::v1::EnvVarSource {
            secret_key_ref: Some(k8s_openapi::api::core::v1::SecretKeySelector {
                name: secret.to_string(),
                key: env.to_string(),
                optional: None,
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub fn stateful_set(
    db: &Database,
    name: &str,
    namespace: &str,
    owner: &OwnerReference,
) -> StatefulSet {
    let secret = database_secret_name(name);
    let mut env: Vec<EnvVar> = ["POSTGRES_USER", "POSTGRES_PASSWORD", "POSTGRES_DB"]
        .iter()
        .map(|key| from_secret(key, &secret))
        .collect();
    env.push(EnvVar {
        name: "PGDATA".to_string(),
        value: Some(PGDATA.to_string()),
        ..Default::default()
    });

    let container = Container {
        name: "postgres".to_string(),
        image: Some(format!("postgres:{}-alpine", db.spec.version)),
        ports: Some(vec![ContainerPort {
            name: Some("postgres".to_string()),
            container_port: POSTGRES_PORT,
            ..Default::default()
        }]),
        env: Some(env),
        volume_mounts: Some(vec![VolumeMount {
            name: "data".to_string(),
            mount_path: DATA_MOUNT.to_string(),
            ..Default::default()
        }]),
        // Lista cuando acepta conexiones de verdad (no solo cuando abre el puerto).
        readiness_probe: Some(Probe {
            exec: Some(ExecAction {
                command: Some(
                    [
                        "pg_isready",
                        "-h",
                        "127.0.0.1",
                        "-U",
                        POSTGRES_USER,
                        "-d",
                        POSTGRES_DB,
                    ]
                    .map(String::from)
                    .to_vec(),
                ),
            }),
            period_seconds: Some(5),
            ..Default::default()
        }),
        resources: Some(ResourceRequirements {
            requests: Some(BTreeMap::from([
                ("cpu".to_string(), Quantity("50m".to_string())),
                ("memory".to_string(), Quantity("128Mi".to_string())),
            ])),
            ..Default::default()
        }),
        ..Default::default()
    };

    StatefulSet {
        metadata: metadata(name, namespace, owner),
        spec: Some(StatefulSetSpec {
            // Una base suspendida (proyecto vencido) se apaga; sus datos quedan en el volumen.
            replicas: Some(
                if kube::ResourceExt::annotations(db).contains_key(paas_core::SUSPENDED_ANNOTATION)
                {
                    0
                } else {
                    1
                },
            ),
            service_name: Some(name.to_string()),
            selector: LabelSelector {
                match_labels: Some(labels(name)),
                ..Default::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(labels(name)),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    // No necesita hablar con Kubernetes: sin token de la cuenta de servicio.
                    automount_service_account_token: Some(false),
                    containers: vec![container],
                    ..Default::default()
                }),
            },
            volume_claim_templates: Some(vec![PersistentVolumeClaim {
                metadata: ObjectMeta {
                    name: Some("data".to_string()),
                    labels: Some(labels(name)),
                    ..Default::default()
                },
                spec: Some(PersistentVolumeClaimSpec {
                    access_modes: Some(vec!["ReadWriteOnce".to_string()]),
                    resources: Some(VolumeResourceRequirements {
                        requests: Some(BTreeMap::from([(
                            "storage".to_string(),
                            Quantity(db.spec.storage.clone()),
                        )])),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }]),
            // Borrar la base borra también su volumen (no quedan discos huérfanos).
            persistent_volume_claim_retention_policy: Some(
                StatefulSetPersistentVolumeClaimRetentionPolicy {
                    when_deleted: Some("Delete".to_string()),
                    when_scaled: Some("Retain".to_string()),
                },
            ),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub fn service(name: &str, namespace: &str, owner: &OwnerReference) -> Service {
    Service {
        metadata: metadata(name, namespace, owner),
        spec: Some(ServiceSpec {
            selector: Some(labels(name)),
            ports: Some(vec![ServicePort {
                name: Some("postgres".to_string()),
                port: POSTGRES_PORT,
                target_port: Some(IntOrString::String("postgres".to_string())),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use paas_core::DatabaseSpec;

    fn owner() -> OwnerReference {
        OwnerReference {
            api_version: "paas.dev/v1alpha1".into(),
            kind: "Database".into(),
            name: "db".into(),
            uid: "1".into(),
            controller: Some(true),
            ..Default::default()
        }
    }

    fn db() -> Database {
        Database::new(
            "db",
            serde_json::from_str::<DatabaseSpec>(r#"{"storage":"2Gi"}"#).unwrap(),
        )
    }

    #[test]
    fn passwords_are_random_and_url_safe() {
        let a = generate_password();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(a, generate_password());
    }

    #[test]
    fn secret_has_connection_url() {
        let s = secret("db", "team-a", &owner(), "pw");
        let data = s.string_data.unwrap();
        assert_eq!(data["DATABASE_URL"], "postgres://app:pw@db:5432/app");
        assert_eq!(data["PGHOST"], "db");
        assert_eq!(s.metadata.name.as_deref(), Some("db-credentials"));
    }

    #[test]
    fn stateful_set_has_persistent_volume() {
        let sts = stateful_set(&db(), "db", "team-a", &owner());
        let spec = sts.spec.unwrap();
        let pvc = &spec.volume_claim_templates.unwrap()[0];
        let storage = &pvc
            .spec
            .as_ref()
            .unwrap()
            .resources
            .as_ref()
            .unwrap()
            .requests
            .as_ref()
            .unwrap()["storage"];
        assert_eq!(storage.0, "2Gi");
        assert_eq!(
            spec.persistent_volume_claim_retention_policy
                .unwrap()
                .when_deleted
                .as_deref(),
            Some("Delete")
        );
        let container = &spec.template.spec.unwrap().containers[0];
        assert_eq!(container.image.as_deref(), Some("postgres:17-alpine"));
        // La contraseña nunca va escrita en el StatefulSet.
        let pw = container
            .env
            .as_ref()
            .unwrap()
            .iter()
            .find(|e| e.name == "POSTGRES_PASSWORD")
            .unwrap();
        assert!(pw.value.is_none());
    }

    #[test]
    fn database_pods_are_distinguishable_from_app_pods() {
        assert_eq!(labels("db")[COMPONENT_LABEL], DATABASE_COMPONENT);
    }
}
