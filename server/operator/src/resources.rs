//! Traduce una `App` a los recursos nativos de Kubernetes.
//!
//! Son funciones puras: reciben la App y devuelven objetos, sin llamar al cluster.
//! Eso las hace fáciles de testear y de razonar.

use k8s_openapi::api::apps::v1::{Deployment, DeploymentSpec};
use k8s_openapi::api::core::v1::{
    Container, ContainerPort, EnvVar, EnvVarSource, PodSpec, PodTemplateSpec, Probe,
    SecretKeySelector, Service, ServicePort, ServiceSpec, TCPSocketAction,
};
use k8s_openapi::api::networking::v1::{
    HTTPIngressPath, HTTPIngressRuleValue, Ingress, IngressBackend, IngressRule,
    IngressServiceBackend, IngressSpec, NetworkPolicy, NetworkPolicyIngressRule, NetworkPolicyPeer,
    NetworkPolicySpec, ServiceBackendPort,
};
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{LabelSelector, ObjectMeta, OwnerReference};
use k8s_openapi::apimachinery::pkg::util::intstr::IntOrString;
use std::collections::{BTreeMap, HashSet};

use kube::api::{ApiResource, DynamicObject};
use paas_core::{
    App, DATABASE_ENV_KEYS, MANAGED_BY_LABEL, MANAGED_BY_VALUE, Route, app_env_secret_name,
    database_secret_name, selector_labels,
};
use serde_json::json;

use crate::config::{Config, SleepConfig};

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

/// Variable que toma su valor de una clave de un Secret.
fn from_secret(name: &str, secret: &str, key: &str) -> EnvVar {
    EnvVar {
        name: name.to_string(),
        value_from: Some(EnvVarSource {
            secret_key_ref: Some(SecretKeySelector {
                name: secret.to_string(),
                key: key.to_string(),
                optional: None,
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Variables de entorno del contenedor:
/// 1. las de la base de datos conectada (desde su Secret de credenciales),
/// 2. las del usuario: en texto plano o, si son secretas, desde `<app>-env`.
///
/// Van en ese orden para que una variable del usuario pueda reemplazar a una de
/// la base (en Kubernetes, si un nombre se repite, gana la última).
pub fn env_vars(app: &App, name: &str) -> Vec<EnvVar> {
    let mut env = Vec::new();
    if let Some(db) = &app.spec.database {
        let secret = database_secret_name(db);
        env.extend(
            DATABASE_ENV_KEYS
                .iter()
                .map(|key| from_secret(key, &secret, key)),
        );
    }
    let env_secret = app_env_secret_name(name);
    env.extend(app.spec.env.iter().map(|e| {
        if e.secret {
            from_secret(&e.name, &env_secret, &e.name)
        } else {
            EnvVar {
                name: e.name.clone(),
                value: Some(e.value.clone()),
                ..Default::default()
            }
        }
    }));
    env
}

pub fn deployment(app: &App, name: &str, namespace: &str, owner: &OwnerReference) -> Deployment {
    let labels = selector_labels(name);
    let env = env_vars(app, name);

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
            replicas: Some(paas_core::effective_replicas(app)),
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
                    // No necesita hablar con Kubernetes: sin token de la cuenta de servicio.
                    automount_service_account_token: Some(false),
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

fn path_to(path: &str, service: &str) -> HTTPIngressPath {
    HTTPIngressPath {
        path: Some(path.to_string()),
        path_type: "Prefix".to_string(),
        backend: IngressBackend {
            service: Some(IngressServiceBackend {
                name: service.to_string(),
                port: Some(ServiceBackendPort {
                    name: Some(PORT_NAME.to_string()),
                    ..Default::default()
                }),
            }),
            ..Default::default()
        },
    }
}

fn ingress_for(
    meta: ObjectMeta,
    host: &str,
    paths: Vec<HTTPIngressPath>,
    config: &Config,
) -> Ingress {
    Ingress {
        metadata: meta,
        spec: Some(IngressSpec {
            ingress_class_name: config.ingress_class.clone(),
            rules: Some(vec![IngressRule {
                host: Some(host.to_string()),
                http: Some(HTTPIngressRuleValue { paths }),
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Etiqueta de los recursos extra que crea una ruta (para limpiarlos si se quita).
pub const ROUTE_OF_LABEL: &str = "paas.dev/route-of";

/// Recurso `Middleware` de Traefik (usado para quitar el prefijo de una ruta).
pub fn middleware_resource() -> ApiResource {
    ApiResource {
        group: "traefik.io".into(),
        version: "v1alpha1".into(),
        api_version: "traefik.io/v1alpha1".into(),
        kind: "Middleware".into(),
        plural: "middlewares".into(),
    }
}

/// Todo lo que expone una App en su dominio.
pub struct Routing {
    /// Ingress principal: `/` → la App, más las rutas que no quitan prefijo.
    pub main: Ingress,
    /// Una por ruta que quita el prefijo: su Ingress y el Middleware que lo quita.
    pub stripped: Vec<(Ingress, DynamicObject)>,
}

/// Ingress de la App y de sus rutas hacia otras Apps del proyecto.
///
/// Quitar el prefijo no es parte del estándar Ingress: se hace con un
/// Middleware de Traefik. Con otro controlador, esas rutas se publican sin
/// quitar el prefijo.
/// Service (ExternalName) del "despertador" de la API, uno por proyecto: el
/// Ingress de una app dormida apunta aquí en vez de a la app.
pub const WAKER_SERVICE: &str = "paas-waker";

pub fn waker_service(namespace: &str, sleep: &SleepConfig) -> Service {
    Service {
        metadata: ObjectMeta {
            name: Some(WAKER_SERVICE.to_string()),
            namespace: Some(namespace.to_string()),
            labels: Some(BTreeMap::from([(
                MANAGED_BY_LABEL.to_string(),
                MANAGED_BY_VALUE.to_string(),
            )])),
            ..Default::default()
        },
        spec: Some(ServiceSpec {
            type_: Some("ExternalName".to_string()),
            external_name: Some(sleep.waker_host.clone()),
            // Mismo nombre de puerto que las apps: el Ingress no distingue.
            ports: Some(vec![ServicePort {
                name: Some(PORT_NAME.to_string()),
                port: sleep.waker_port,
                ..Default::default()
            }]),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Ingress de una App. `waking`: apps (esta o destinos de sus rutas) que están
/// dormidas o despertando; sus rutas van al despertador hasta que estén listas.
pub fn routing(
    app: &App,
    name: &str,
    namespace: &str,
    host: &str,
    owner: &OwnerReference,
    config: &Config,
    waking: &HashSet<String>,
) -> Routing {
    let path_to = |path: &str, target: &str| {
        let service = if waking.contains(target) {
            WAKER_SERVICE
        } else {
            target
        };
        path_to(path, service)
    };
    let can_strip = config.ingress_controller == "traefik";
    let (stripped_routes, plain_routes): (Vec<&Route>, Vec<&Route>) = app
        .spec
        .routes
        .iter()
        .partition(|r| r.strip_prefix && can_strip);

    let mut paths = vec![path_to("/", name)];
    paths.extend(plain_routes.iter().map(|r| path_to(&r.path, &r.app)));
    let main = ingress_for(metadata(name, namespace, owner), host, paths, config);

    let route_meta = |object: String, annotations: Option<BTreeMap<String, String>>| {
        let mut labels = selector_labels(name);
        labels.insert(ROUTE_OF_LABEL.to_string(), name.to_string());
        ObjectMeta {
            name: Some(object),
            namespace: Some(namespace.to_string()),
            labels: Some(labels),
            annotations,
            owner_references: Some(vec![owner.clone()]),
            ..Default::default()
        }
    };

    let stripped = stripped_routes
        .iter()
        .enumerate()
        .map(|(i, route)| {
            let mw_name = format!("{name}-strip-{i}");
            let mut middleware = DynamicObject::new(&mw_name, &middleware_resource())
                .data(json!({ "spec": { "stripPrefix": { "prefixes": [route.path] } } }));
            middleware.metadata = route_meta(mw_name.clone(), None);

            let annotations = BTreeMap::from([(
                "traefik.ingress.kubernetes.io/router.middlewares".to_string(),
                format!("{namespace}-{mw_name}@kubernetescrd"),
            )]);
            let ingress = ingress_for(
                route_meta(format!("{name}-route-{i}"), Some(annotations)),
                host,
                vec![path_to(&route.path, &route.app)],
                config,
            );
            (ingress, middleware)
        })
        .collect();

    Routing { main, stripped }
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
    use paas_core::{AppSpec, EnvVar as AppEnvVar, INSTANCE_LABEL, Route};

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
                source: None,
                port: 3000,
                replicas: 2,
                env: vec![AppEnvVar {
                    name: "MODE".into(),
                    value: "prod".into(),
                    secret: false,
                }],
                host: None,
                restarted_at: None,
                database: None,
                routes: vec![],
                auto_sleep: false,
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
        let routing = routing(
            &app(),
            "web",
            "team-a",
            "web-team-a.localhost",
            &owner(),
            &test_config(),
            &HashSet::new(),
        );
        assert!(routing.stripped.is_empty());
        let rule = &routing.main.spec.unwrap().rules.unwrap()[0];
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

    fn env_names(env: &[EnvVar]) -> Vec<&str> {
        env.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn database_and_secret_vars_come_from_secrets() {
        let mut a = app();
        a.spec.database = Some("db".into());
        a.spec.env.push(AppEnvVar {
            name: "API_KEY".into(),
            value: String::new(),
            secret: true,
        });
        let env = env_vars(&a, "web");
        // Primero las de la base, luego las del usuario (que pueden reemplazarlas).
        assert_eq!(
            env_names(&env),
            vec![
                "DATABASE_URL",
                "PGHOST",
                "PGPORT",
                "PGUSER",
                "PGPASSWORD",
                "PGDATABASE",
                "MODE",
                "API_KEY"
            ]
        );
        let db_ref = env[0]
            .value_from
            .as_ref()
            .unwrap()
            .secret_key_ref
            .as_ref()
            .unwrap();
        assert_eq!(
            (db_ref.name.as_str(), db_ref.key.as_str()),
            ("db-credentials", "DATABASE_URL")
        );
        assert_eq!(env[6].value.as_deref(), Some("prod"));
        let secret_ref = env[7]
            .value_from
            .as_ref()
            .unwrap()
            .secret_key_ref
            .as_ref()
            .unwrap();
        assert_eq!(
            (secret_ref.name.as_str(), secret_ref.key.as_str()),
            ("web-env", "API_KEY")
        );
        assert!(
            env[7].value.is_none(),
            "el valor secreto nunca va en el Deployment"
        );
    }

    #[test]
    fn routes_add_paths_and_strip_middlewares() {
        let mut a = app();
        a.spec.routes = vec![
            Route {
                path: "/api".into(),
                app: "server".into(),
                strip_prefix: true,
            },
            Route {
                path: "/static".into(),
                app: "cdn".into(),
                strip_prefix: false,
            },
        ];
        let r = routing(
            &a,
            "web",
            "team-a",
            "web-team-a.localhost",
            &owner(),
            &test_config(),
            &HashSet::new(),
        );

        let main_paths: Vec<_> = r.main.spec.unwrap().rules.unwrap()[0]
            .http
            .as_ref()
            .unwrap()
            .paths
            .iter()
            .map(|p| {
                (
                    p.path.clone().unwrap(),
                    p.backend.service.as_ref().unwrap().name.clone(),
                )
            })
            .collect();
        assert_eq!(
            main_paths,
            vec![("/".into(), "web".into()), ("/static".into(), "cdn".into())]
        );

        assert_eq!(r.stripped.len(), 1);
        let (ingress, middleware) = &r.stripped[0];
        assert_eq!(ingress.metadata.name.as_deref(), Some("web-route-0"));
        assert_eq!(
            ingress.metadata.annotations.as_ref().unwrap()["traefik.ingress.kubernetes.io/router.middlewares"],
            "team-a-web-strip-0@kubernetescrd"
        );
        assert_eq!(
            middleware.data["spec"]["stripPrefix"]["prefixes"][0],
            "/api"
        );
        assert_eq!(
            ingress.metadata.labels.as_ref().unwrap()[ROUTE_OF_LABEL],
            "web"
        );
    }

    #[test]
    fn without_traefik_routes_keep_their_prefix() {
        let mut a = app();
        a.spec.routes = vec![Route {
            path: "/api".into(),
            app: "server".into(),
            strip_prefix: true,
        }];
        let mut cfg = test_config();
        cfg.ingress_controller = "nginx".into();
        let r = routing(&a, "web", "team-a", "h", &owner(), &cfg, &HashSet::new());
        assert!(r.stripped.is_empty());
        assert_eq!(
            r.main.spec.unwrap().rules.unwrap()[0]
                .http
                .as_ref()
                .unwrap()
                .paths
                .len(),
            2
        );
    }

    #[test]
    fn sleeping_backends_go_to_the_waker() {
        let mut a = app();
        a.spec.routes = vec![Route {
            path: "/api".into(),
            app: "api".into(),
            strip_prefix: false,
        }];
        let backends = |waking: &[&str]| -> Vec<String> {
            let waking = waking.iter().map(|s| s.to_string()).collect();
            let r = routing(&a, "web", "team-a", "h", &owner(), &test_config(), &waking);
            r.main.spec.unwrap().rules.unwrap()[0]
                .http
                .as_ref()
                .unwrap()
                .paths
                .iter()
                .map(|p| p.backend.service.as_ref().unwrap().name.clone())
                .collect()
        };
        assert_eq!(backends(&[]), ["web", "api"]);
        assert_eq!(backends(&["web"]), [WAKER_SERVICE, "api"]);
        assert_eq!(backends(&["api"]), ["web", WAKER_SERVICE]);
    }

    #[test]
    fn waker_is_an_external_name_with_the_app_port_name() {
        let sleep = SleepConfig {
            waker_host: "paas-api.paas-system.svc.cluster.local".into(),
            waker_port: 8091,
            metrics_service: "traefik-metrics:9100".into(),
            idle_minutes: 30,
        };
        let svc = waker_service("team-a", &sleep);
        let spec = svc.spec.unwrap();
        assert_eq!(spec.type_.as_deref(), Some("ExternalName"));
        assert_eq!(
            spec.external_name.as_deref(),
            Some("paas-api.paas-system.svc.cluster.local")
        );
        let port = &spec.ports.unwrap()[0];
        assert_eq!((port.name.as_deref(), port.port), (Some(PORT_NAME), 8091));
    }
}
