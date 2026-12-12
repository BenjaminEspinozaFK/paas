//! Tipos compartidos de la plataforma: el recurso `App` (CRD) y convenciones comunes.
//!
//! Este crate no habla con Kubernetes: solo define *qué* es una App.
//! El operator y la API lo usan para que ambos hablen exactamente el mismo idioma.

mod build;
pub mod cluster;
mod database;
#[cfg(feature = "net")]
pub mod git;
#[cfg(feature = "net")]
pub mod github;

pub use build::*;
pub use database::*;

use std::collections::BTreeMap;

use kube::CustomResource;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Grupo de la API de Kubernetes de nuestros recursos (`kubectl get apps.paas.dev`).
pub const API_GROUP: &str = "paas.dev";

/// Nombre con el que el operator se identifica al aplicar cambios (server-side apply).
pub const FIELD_MANAGER: &str = "paas-operator";

/// Etiquetas estándar de Kubernetes que ponemos en todo lo que creamos.
pub const MANAGED_BY_LABEL: &str = "app.kubernetes.io/managed-by";
pub const MANAGED_BY_VALUE: &str = "paas";
pub const INSTANCE_LABEL: &str = "app.kubernetes.io/instance";
/// Distingue los recursos de una base de datos de los de una App.
pub const COMPONENT_LABEL: &str = "app.kubernetes.io/component";

/// Anotación de una App o Database apagada por la plataforma porque su proyecto
/// u organización venció (valor: el motivo). Al quitarla vuelve a encenderse.
pub const SUSPENDED_ANNOTATION: &str = "paas.dev/suspended";
/// Anotación de una App dormida por falta de visitas (valor: desde cuándo).
pub const SLEEPING_ANNOTATION: &str = "paas.dev/sleeping";

/// Réplicas que realmente deben correr: 0 si la App está suspendida o dormida,
/// sin cambiar las que pidió el usuario (`spec.replicas`).
pub fn effective_replicas(app: &App) -> i32 {
    use kube::ResourceExt;
    let annotations = app.annotations();
    if annotations.contains_key(SUSPENDED_ANNOTATION)
        || annotations.contains_key(SLEEPING_ANNOTATION)
    {
        0
    } else {
        app.spec.replicas
    }
}

/// Secret donde la API guarda los valores de las variables secretas de una App.
pub fn app_env_secret_name(app: &str) -> String {
    format!("{app}-env")
}

/// Una aplicación desplegada en la plataforma.
///
/// El usuario describe lo que quiere (imagen, puerto, réplicas…) y el operator
/// se encarga de crear y mantener el Deployment, el Service y el Ingress.
#[derive(CustomResource, Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
#[kube(
    group = "paas.dev",
    version = "v1alpha1",
    kind = "App",
    plural = "apps",
    shortname = "papp",
    namespaced,
    status = "AppStatus",
    printcolumn = r#"{"name":"Phase","type":"string","jsonPath":".status.phase"}"#,
    printcolumn = r#"{"name":"Ready","type":"integer","jsonPath":".status.readyReplicas"}"#,
    printcolumn = r#"{"name":"URL","type":"string","jsonPath":".status.url"}"#,
    printcolumn = r#"{"name":"Image","type":"string","jsonPath":".spec.image","priority":1}"#,
    printcolumn = r#"{"name":"Age","type":"date","jsonPath":".metadata.creationTimestamp"}"#
)]
#[serde(rename_all = "camelCase")]
pub struct AppSpec {
    /// Imagen OCI a desplegar, por ejemplo `ghcr.io/usuario/mi-app:latest`.
    /// Si la App tiene `source`, la escribe la plataforma tras cada build
    /// (vacía hasta que termina el primero).
    #[serde(default)]
    pub image: String,

    /// Repositorio Git desde el que la plataforma construye la imagen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<GitSource>,

    /// Puerto en el que la aplicación escucha dentro del contenedor.
    #[serde(default = "default_port")]
    #[schemars(range(min = 1, max = 65535))]
    pub port: i32,

    /// Cantidad de copias de la aplicación. `0` la detiene sin borrarla.
    #[serde(default = "default_replicas")]
    #[schemars(range(min = 0, max = 20))]
    pub replicas: i32,

    /// Variables de entorno que recibe la aplicación.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvVar>,

    /// Dominio público. Si se omite, se genera `<app>-<namespace>.<dominio base>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,

    /// Base de datos del proyecto a la que se conecta. La App recibe
    /// `DATABASE_URL`, `PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD` y `PGDATABASE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub database: Option<String>,

    /// Rutas de este dominio que se envían a otra App del proyecto
    /// (por ejemplo `/api` → `server`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,

    /// Apagarse sola si no recibe visitas por un rato, y despertar con la
    /// siguiente visita (ver el operator, módulo `sleep`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_sleep: bool,

    /// Momento del último reinicio pedido (RFC 3339). Cambiarlo reinicia todas
    /// las réplicas de forma escalonada, sin cortar el servicio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restarted_at: Option<String>,
}

fn default_port() -> i32 {
    8080
}

/// De dónde construir la imagen de una App.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GitSource {
    /// URL HTTPS del repositorio, por ejemplo `https://github.com/usuario/repo`.
    #[schemars(length(min = 1))]
    pub repo: String,
    #[serde(default = "default_branch")]
    pub branch: String,
    /// Carpeta del repo que se usa como contexto del build (`.` = la raíz).
    #[serde(default = "default_context")]
    pub context: String,
    /// Ruta del Dockerfile, relativa a `context`.
    #[serde(default = "default_dockerfile")]
    pub dockerfile: String,
    /// Construir y desplegar solo cada vez que cambia la rama.
    #[serde(default = "default_true")]
    pub auto_deploy: bool,
}

fn default_branch() -> String {
    "main".to_string()
}

fn default_context() -> String {
    ".".to_string()
}

fn default_dockerfile() -> String {
    "Dockerfile".to_string()
}

fn default_true() -> bool {
    true
}

fn default_replicas() -> i32 {
    1
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
pub struct EnvVar {
    #[schemars(length(min = 1))]
    pub name: String,
    /// Valor en texto plano. Vacío si la variable es secreta.
    #[serde(default)]
    pub value: String,
    /// Si es `true`, el valor vive en el Secret `<app>-env` (ver `app_env_secret_name`)
    /// y no en este recurso.
    #[serde(default, skip_serializing_if = "is_false")]
    pub secret: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

/// Una ruta del dominio de la App que atiende otra App del mismo proyecto.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    /// Prefijo de la ruta, por ejemplo `/api`.
    #[schemars(length(min = 2))]
    pub path: String,
    /// App del proyecto que recibe esas peticiones.
    #[schemars(length(min = 1))]
    pub app: String,
    /// Si es `true`, el prefijo se quita antes de reenviar (`/api/tasks` → `/tasks`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub strip_prefix: bool,
}

/// Lo que el operator observa del estado real de la App.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppStatus {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<AppPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub ready_replicas: i32,
    /// Problema detectado, si lo hay. La UI lo explica en lenguaje humano.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<AppIssue>,
    /// Detalle técnico del estado (por ejemplo, el mensaje de Kubernetes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Veces que se reiniciaron los contenedores de la App (sumando réplicas).
    #[serde(default)]
    pub restarts: i32,
    /// `metadata.generation` del spec que el operator ya procesó.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_generation: Option<i64>,
    /// Último build de la App (si se construye desde Git).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_build: Option<BuildSummary>,
}

/// Resumen del último build, para mostrarlo junto al estado de la App.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct BuildSummary {
    pub name: String,
    pub commit: String,
    pub phase: BuildPhase,
}

/// Fase de alto nivel de una App, pensada para mostrarse directamente en la UI.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
pub enum AppPhase {
    /// Recién creada; el operator aún no la procesa.
    Pending,
    /// Hay réplicas arrancando o actualizándose.
    Deploying,
    /// Todas las réplicas pedidas están listas.
    Running,
    /// `replicas: 0`: la app existe pero está apagada.
    Stopped,
    /// Kubernetes no logró desplegarla.
    Failed,
    /// Construyendo la primera imagen desde Git (todavía no hay nada que correr).
    Building,
    /// Apagada por la plataforma: el proyecto o la organización venció.
    Suspended,
    /// Dormida por falta de visitas: despierta con la siguiente.
    Sleeping,
}

/// Problemas que el operator sabe reconocer en las réplicas de una App.
/// Son códigos estables: la UI los traduce y explica cómo resolverlos.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, JsonSchema)]
pub enum AppIssue {
    /// La imagen no existe, la etiqueta está mal o es privada.
    ImagePullFailed,
    /// El contenedor se cae al iniciar una y otra vez.
    CrashLooping,
    /// El contenedor superó su límite de memoria y Kubernetes lo terminó.
    OutOfMemory,
    /// El contenedor corre, pero nada escucha en el puerto configurado.
    PortNotListening,
    /// La configuración del contenedor es inválida (p. ej. una referencia rota).
    ConfigError,
    /// No hay recursos libres en el cluster para ubicar la réplica.
    Unschedulable,
    /// El despliegue no terminó dentro del plazo.
    DeployTimeout,
    /// El build desde Git falló y no hay ninguna imagen anterior que correr.
    BuildFailed,
    /// El proyecto llegó a su cuota (CPU, memoria o pods): no caben más réplicas.
    QuotaExceeded,
}

/// Etiquetas que identifican los recursos que pertenecen a una App.
/// Se usan también como selector, por lo que **no deben cambiar** una vez creada.
pub fn selector_labels(app_name: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        (INSTANCE_LABEL.to_string(), app_name.to_string()),
        (MANAGED_BY_LABEL.to_string(), MANAGED_BY_VALUE.to_string()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use kube::CustomResourceExt;

    #[test]
    fn spec_applies_defaults() {
        let spec: AppSpec = serde_json::from_str(r#"{"image":"nginx"}"#).unwrap();
        assert_eq!(spec.source, None);
        assert_eq!(spec.port, 8080);
        assert_eq!(spec.replicas, 1);
        assert!(spec.env.is_empty());
        assert_eq!(spec.host, None);
        assert_eq!(spec.restarted_at, None);
        assert_eq!(spec.database, None);
        assert!(spec.routes.is_empty());
    }

    #[test]
    fn crd_has_expected_identity() {
        let crd = App::crd();
        assert_eq!(crd.spec.group, API_GROUP);
        assert_eq!(crd.spec.names.kind, "App");
        assert_eq!(crd.spec.scope, "Namespaced");
    }

    #[test]
    fn git_source_defaults() {
        let src: GitSource = serde_json::from_str(r#"{"repo":"https://github.com/a/b"}"#).unwrap();
        assert_eq!(src.branch, "main");
        assert_eq!(src.context, ".");
        assert_eq!(src.dockerfile, "Dockerfile");
        assert!(src.auto_deploy);
    }

    #[test]
    fn secret_flag_is_omitted_when_false() {
        let plain = EnvVar {
            name: "A".into(),
            value: "1".into(),
            secret: false,
        };
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"name":"A","value":"1"}"#
        );
    }
}
