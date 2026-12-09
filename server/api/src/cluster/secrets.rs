//! Secret `<app>-env` con los valores de las variables secretas de una App.
//!
//! Los valores nunca se guardan en el recurso `App` (que ven más personas y
//! herramientas): el operator los inyecta desde este Secret.

use std::collections::BTreeMap;

use k8s_openapi::ByteString;
use k8s_openapi::api::core::v1::Secret;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::{ObjectMeta, OwnerReference};
use kube::api::{DeleteParams, Patch, PatchParams};
use kube::{Api, Client};
use paas_core::{MANAGED_BY_LABEL, MANAGED_BY_VALUE, app_env_secret_name, selector_labels};

/// Nombre con el que la API se identifica al aplicar cambios.
const FIELD_MANAGER: &str = "paas-api";

/// Convierte el `data` de un Secret (bytes) a texto.
pub fn decode(data: Option<BTreeMap<String, ByteString>>) -> BTreeMap<String, String> {
    data.unwrap_or_default()
        .into_iter()
        .map(|(k, v)| (k, String::from_utf8_lossy(&v.0).into_owned()))
        .collect()
}

fn api(client: &Client, namespace: &str) -> Api<Secret> {
    Api::namespaced(client.clone(), namespace)
}

/// Valores secretos actuales de una App (vacío si no tiene).
pub async fn app_env(
    client: &Client,
    namespace: &str,
    app: &str,
) -> kube::Result<BTreeMap<String, String>> {
    let secret = api(client, namespace)
        .get_opt(&app_env_secret_name(app))
        .await?;
    Ok(decode(secret.and_then(|s| s.data)))
}

/// Guarda exactamente estos valores (las claves que no estén se eliminan).
/// Con `owner`, el Secret se borra solo cuando se borra la App.
pub async fn apply_app_env(
    client: &Client,
    namespace: &str,
    app: &str,
    values: &BTreeMap<String, String>,
    owner: Option<OwnerReference>,
) -> kube::Result<()> {
    let name = app_env_secret_name(app);
    let mut labels = selector_labels(app);
    labels.insert(MANAGED_BY_LABEL.into(), MANAGED_BY_VALUE.into());
    let secret = Secret {
        metadata: ObjectMeta {
            name: Some(name.clone()),
            namespace: Some(namespace.to_string()),
            labels: Some(labels),
            owner_references: owner.map(|o| vec![o]),
            ..Default::default()
        },
        data: Some(
            values
                .iter()
                .map(|(k, v)| (k.clone(), ByteString(v.as_bytes().to_vec())))
                .collect(),
        ),
        ..Default::default()
    };
    api(client, namespace)
        .patch(
            &name,
            &PatchParams::apply(FIELD_MANAGER).force(),
            &Patch::Apply(&secret),
        )
        .await
        .map(|_| ())
}

/// Borra el Secret de variables (si la App ya no tiene variables secretas).
pub async fn delete_app_env(client: &Client, namespace: &str, app: &str) -> kube::Result<()> {
    match api(client, namespace)
        .delete(&app_env_secret_name(app), &DeleteParams::default())
        .await
    {
        Ok(_) => Ok(()),
        Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
        Err(e) => Err(e),
    }
}
