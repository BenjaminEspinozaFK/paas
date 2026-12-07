use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::Namespace;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{DeleteParams, PostParams};
use kube::{Api, Client};
use paas_core::{MANAGED_BY_LABEL, MANAGED_BY_VALUE};

pub const ORG_LABEL: &str = "paas.dev/org";
pub const PROJECT_LABEL: &str = "paas.dev/project";

/// Nombre del namespace de un proyecto.
pub fn name_for(org: &str, project: &str) -> String {
    format!("{org}-{project}")
}

/// Namespace de un proyecto, con etiquetas y Pod Security `baseline`
/// (bloquea contenedores privilegiados y accesos al host).
pub fn build(org: &str, project: &str) -> Namespace {
    Namespace {
        metadata: ObjectMeta {
            name: Some(name_for(org, project)),
            labels: Some(BTreeMap::from([
                (MANAGED_BY_LABEL.into(), MANAGED_BY_VALUE.into()),
                (ORG_LABEL.into(), org.into()),
                (PROJECT_LABEL.into(), project.into()),
                (
                    "pod-security.kubernetes.io/enforce".into(),
                    "baseline".into(),
                ),
            ])),
            ..Default::default()
        },
        ..Default::default()
    }
}

pub async fn create(client: &Client, namespace: &Namespace) -> kube::Result<()> {
    Api::<Namespace>::all(client.clone())
        .create(&PostParams::default(), namespace)
        .await
        .map(|_| ())
}

/// Borra el namespace (y con él todas sus Apps). Si ya no existe, no es error.
pub async fn delete(client: &Client, name: &str) -> kube::Result<()> {
    match Api::<Namespace>::all(client.clone())
        .delete(name, &DeleteParams::background())
        .await
    {
        Ok(_) => Ok(()),
        Err(kube::Error::Api(status)) if status.code == 404 => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn namespace_is_labeled() {
        let ns = build("acme", "shop");
        assert_eq!(ns.metadata.name.as_deref(), Some("acme-shop"));
        let labels = ns.metadata.labels.unwrap();
        assert_eq!(labels[PROJECT_LABEL], "shop");
        assert_eq!(labels[ORG_LABEL], "acme");
        assert_eq!(labels["pod-security.kubernetes.io/enforce"], "baseline");
    }
}
