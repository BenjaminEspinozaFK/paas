//! Traduce una `App` a los recursos nativos de Kubernetes.
//!
//! Son funciones puras: reciben la App y devuelven objetos, sin llamar al cluster.
//! Eso las hace fáciles de testear y de razonar.

use k8s_openapi::api::apps::v1::{Deployment, DeploymentSpec};
use k8s_openapi::api::core::v1::{
    Container, ContainerPort, EnvVar, PodSpec, PodTemplateSpec, Probe, Service, ServicePort,
    ServiceSpec, TCPSocketAction,
};
use k8s_openapi::api::networking::v1::{
    HTTPIngressPath, HTTPIngressRuleValue, Ingress, IngressBackend, IngressRule,
    IngressServiceBackend, IngressSpec, NetworkPolicy, NetworkPolicyIngressRule, NetworkPolicyPeer,
    NetworkPolicySpec, ServiceBackendPort,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use std::collections::BTreeMap;

use paas_core::{App, MANAGED_BY_LABEL, MANAGED_BY_VALUE, selector_labels};

use crate::config::Config;

/// Nombre del puerto, compartido por el contenedor, el Service y el Ingress.
const PORT_NAME: &str = "http";
/// Anotación de la plantilla del pod que dispara un reinicio.
pub const RESTARTED_AT_ANNOTATION: &str = "paas.dev/restartedAt";
/// Puerto del Service: siempre 80, apunte a donde apunte el contenedor.
const SERVICE_PORT: i32 = 80;

/// Metadatos comunes. El `ownerReference` hace que Kubernetes borre estos
/// recursos automáticamente cuando se borra la App (garbage collection).
fn metadata(name: &str, namespace: &str, owner: &OwnerReference) -> ObjectMeta {
    ObjectMeta {
        name: Some(name.to_string()),
        namespace: Some(namespace.to_string()),
        labels: Some(selector_labels(name)),
        owner_references: Some(vec![owner.clone()]),
        ..Default::default()
    }
}

pub fn deployment(app: &App, name: &str, namespace: &str, owner: &OwnerReference) -> Deployment {
    let labels = selector_labels(name);
    let env = app
        .spec
        .env
        .iter()
        .map(|e| EnvVar {
            name: e.name.clone(),
            value: Some(e.value.clone()),
            ..Default::default()
        })
        .collect::<Vec<_>>();

    let container = Container {
        name: "app".to_string(),
        image: Some(app.spec.image.clone()),
        ports: Some(vec![ContainerPort {
            name: Some(PORT_NAME.to_string()),
            container_port: app.spec.port,
            ..Default::default()
        }]),
        env: (!env.is_empty()).then_some(env),
        // La réplica solo recibe tráfico cuando el puerto acepta conexiones.
        readiness_probe: Some(Probe {
            tcp_socket: Some(TCPSocketAction {
                port: IntOrString::String(PORT_NAME.to_string()),
                ..Default::default()
            }),
            period_seconds: Some(5),
            ..Default::default()
        }),
        ..Default::default()
    };

    Deployment {
        metadata: metadata(name, namespace, owner),
        spec: Some(DeploymentSpec {
            replicas: Some(app.spec.replicas),
            selector: LabelSelector {
                match_labels: Some(labels.clone()),
                ..Default::default()
            },
            template: PodTemplateSpec {
                metadata: Some(ObjectMeta {
                    labels: Some(labels),
                    // Cambiar esta anotación hace que Kubernetes reemplace las
                    // réplicas una a una (igual que `kubectl rollout restart`).
                    annotations: app.spec.restarted_at.as_ref().map(|at| {
                        BTreeMap::from([(RESTARTED_AT_ANNOTATION.to_string(), at.clone())])
                    }),
                    ..Default::default()
                }),
                spec: Some(PodSpec {
                    containers: vec![container],
                    ..Default::default()
                }),
            },
            // Si en 5 minutos no logra desplegar, Kubernetes lo marca como fallido.
            progress_deadline_seconds: Some(300),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub fn service(name: &str, namespace: &str, owner: &OwnerReference) -> Service {
    Service {
        metadata: metadata(name, namespace, owner),
        spec: Some(ServiceSpec {
            selector: Some(selector_labels(name)),
            ports: Some(vec![ServicePort {
                name: Some(PORT_NAME.to_string()),
                port: SERVICE_PORT,
                target_port: Some(IntOrString::String(PORT_NAME.to_string())),
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

pub fn ingress(
    name: &str,
    namespace: &str,
    host: &str,
    owner: &OwnerReference,
    config: &Config,
) -> Ingress {
    Ingress {
        metadata: metadata(name, namespace, owner),
        spec: Some(IngressSpec {
            ingress_class_name: config.ingress_class.clone(),
            rules: Some(vec![IngressRule {
                host: Some(host.to_string()),
                http: Some(HTTPIngressRuleValue {
                    paths: vec![HTTPIngressPath {
                        path: Some("/".to_string()),
                        path_type: "Prefix".to_string(),
                        backend: IngressBackend {
                            service: Some(IngressServiceBackend {
                                name: name.to_string(),
                                port: Some(ServiceBackendPort {
                                    name: Some(PORT_NAME.to_string()),
                                    ..Default::default()
                                }),
                            }),
                            ..Default::default()
                        },
                    }],
                }),
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Nombre de la NetworkPolicy de aislamiento (una por namespace).
pub const ISOLATION_POLICY: &str = "paas-isolation";

/// Aísla el namespace de un proyecto: sus pods solo reciben tráfico de pods
/// del mismo namespace y del controlador de ingress (la URL pública).
/// Sin esto, una app de otra organización podría llamar a sus servicios
/// internos (APIs, bases de datos) por la red del cluster.
pub fn network_policy(namespace: &str, ingress_namespace: &str) -> NetworkPolicy {
    let namespace_peer = |name: &str| NetworkPolicyPeer {
        namespace_selector: Some(LabelSelector {
            match_labels: Some(BTreeMap::from([(
                "kubernetes.io/metadata.name".to_string(),
                name.to_string(),
            )])),
            ..Default::default()
        }),
        ..Default::default()
    };
    NetworkPolicy {
        metadata: ObjectMeta {
            name: Some(ISOLATION_POLICY.to_string()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([(
                MANAGED_BY_LABEL.to_string(),
                MANAGED_BY_VALUE.to_string(),
            )])),
            ..Default::default()
        },
        spec: Some(NetworkPolicySpec {
            // Selector vacío = todos los pods del namespace.
            pod_selector: Some(LabelSelector::default()),
            policy_types: Some(vec!["Ingress".to_string()]),
            ingress: Some(vec![NetworkPolicyIngressRule {
                from: Some(vec![
                    NetworkPolicyPeer {
                        pod_selector: Some(LabelSelector::default()),
                        ..Default::default()
                    },
                    namespace_peer(ingress_namespace),
                ]),
                ..Default::default()
            }]),
            ..Default::default()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::test_config;
    use paas_core::{AppSpec, EnvVar as AppEnvVar, INSTANCE_LABEL};

    fn owner() -> OwnerReference {
        OwnerReference {
            api_version: "paas.dev/v1alpha1".into(),
            kind: "App".into(),
            name: "web".into(),
            uid: "1234".into(),
            controller: Some(true),
            ..Default::default()
        }
    }

    fn app() -> App {
        App::new(
            "web",
            AppSpec {
                image: "ghcr.io/acme/web:1.0".into(),
                port: 3000,
                replicas: 2,
                env: vec![AppEnvVar {
                    name: "MODE".into(),
                    value: "prod".into(),
                }],
                host: None,
                restarted_at: None,
            },
        )
    }

    #[test]
    fn deployment_reflects_spec() {
        let d = deployment(&app(), "web", "team-a", &owner());
        let spec = d.spec.unwrap();
        assert_eq!(spec.replicas, Some(2));
        let c = &spec.template.spec.unwrap().containers[0];
        assert_eq!(c.image.as_deref(), Some("ghcr.io/acme/web:1.0"));
        assert_eq!(c.ports.as_ref().unwrap()[0].container_port, 3000);
        assert_eq!(c.env.as_ref().unwrap()[0].value.as_deref(), Some("prod"));
        assert_eq!(
            spec.selector
                .match_labels
                .unwrap()
                .get(INSTANCE_LABEL)
                .map(String::as_str),
            Some("web")
        );
        assert_eq!(d.metadata.owner_references.unwrap()[0].uid, "1234");
    }

    #[test]
    fn ingress_routes_host_to_service() {
        let ing = ingress(
            "web",
            "team-a",
            "web-team-a.localhost",
            &owner(),
            &test_config(),
        );
        let rule = &ing.spec.unwrap().rules.unwrap()[0];
        assert_eq!(rule.host.as_deref(), Some("web-team-a.localhost"));
        let backend = rule.http.as_ref().unwrap().paths[0]
            .backend
            .service
            .as_ref()
            .unwrap();
        assert_eq!(backend.name, "web");
    }

    #[test]
    fn network_policy_allows_only_same_namespace_and_ingress() {
        let np = network_policy("team-a", "traefik");
        let spec = np.spec.unwrap();
        assert_eq!(spec.policy_types.unwrap(), vec!["Ingress"]);
        let peers = spec.ingress.unwrap()[0].from.clone().unwrap();
        assert_eq!(peers.len(), 2);
        // 1) cualquier pod del mismo namespace
        assert!(peers[0].namespace_selector.is_none());
        // 2) el namespace del controlador de ingress
        let ns = peers[1]
            .namespace_selector
            .clone()
            .unwrap()
            .match_labels
            .unwrap();
        assert_eq!(ns["kubernetes.io/metadata.name"], "traefik");
    }

    #[test]
    fn restart_sets_pod_template_annotation() {
        let mut a = app();
        assert!(
            deployment(&a, "web", "team-a", &owner())
                .spec
                .unwrap()
                .template
                .metadata
                .unwrap()
                .annotations
                .is_none()
        );
        a.spec.restarted_at = Some("2026-12-08T10:00:00Z".into());
        let annotations = deployment(&a, "web", "team-a", &owner())
            .spec
            .unwrap()
            .template
            .metadata
            .unwrap()
            .annotations
            .unwrap();
        assert_eq!(annotations[RESTARTED_AT_ANNOTATION], "2026-12-08T10:00:00Z");
    }
}
