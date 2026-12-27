use std::collections::BTreeMap;

use k8s_openapi::api::core::v1::{
    LimitRange, LimitRangeItem, LimitRangeSpec, Namespace, ResourceQuota, ResourceQuotaSpec,
};
use k8s_openapi::apimachinery::pkg::api::resource::Quantity;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::ObjectMeta;
use kube::api::{DeleteParams, Patch, PatchParams, PostParams};
use kube::{Api, Client};
use paas_core::{MANAGED_BY_LABEL, MANAGED_BY_VALUE};

use crate::domain::Quota;

/// Nombre de la LimitRange y la ResourceQuota de cada proyecto.
pub const POLICY_NAME: &str = "paas-limits";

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
/// ¿El namespace se está borrando? Kubernetes tarda un rato en vaciarlo, y
/// mientras tanto no se puede crear otro con el mismo nombre.
pub async fn is_terminating(client: &Client, name: &str) -> kube::Result<bool> {
    Ok(Api::<Namespace>::all(client.clone())
        .get_opt(name)
        .await?
        .is_some_and(|ns| ns.metadata.deletion_timestamp.is_some()))
}

/// Borra el namespace de un proyecto. Devuelve `false` (y no borra nada) si
/// existe pero no lo creó paas: la API nunca debe borrar un namespace ajeno,
/// aunque un dato equivocado apunte a él.
pub async fn delete(client: &Client, name: &str) -> kube::Result<bool> {
    let api = Api::<Namespace>::all(client.clone());
    let Some(namespace) = api.get_opt(name).await? else {
        return Ok(true); // ya no existe
    };
    let managed = namespace
        .metadata
        .labels
        .as_ref()
        .and_then(|l| l.get(MANAGED_BY_LABEL))
        .is_some_and(|v| v == MANAGED_BY_VALUE);
    if !managed {
        return Ok(false);
    }
    match api.delete(name, &DeleteParams::background()).await {
        Ok(_) => Ok(true),
        Err(kube::Error::Api(status)) if status.code == 404 => Ok(true),
        Err(e) => Err(e),
    }
}

fn meta(namespace: &str) -> ObjectMeta {
    ObjectMeta {
        name: Some(POLICY_NAME.into()),
        namespace: Some(namespace.into()),
        labels: Some(BTreeMap::from([(
            MANAGED_BY_LABEL.into(),
            MANAGED_BY_VALUE.into(),
        )])),
        ..Default::default()
    }
}

fn quantities(pairs: &[(&str, &str)]) -> BTreeMap<String, Quantity> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), Quantity(v.to_string())))
        .collect()
}

/// Valores por contenedor: los que reciben las apps que no declaran recursos
/// (todas, hoy) y el máximo que puede pedir un solo contenedor.
pub fn limit_range(namespace: &str) -> LimitRange {
    LimitRange {
        metadata: meta(namespace),
        spec: Some(LimitRangeSpec {
            limits: vec![LimitRangeItem {
                type_: "Container".into(),
                default_request: Some(quantities(&[("cpu", "50m"), ("memory", "64Mi")])),
                default: Some(quantities(&[("cpu", "500m"), ("memory", "512Mi")])),
                max: Some(quantities(&[("cpu", "2"), ("memory", "2Gi")])),
                ..Default::default()
            }],
        }),
    }
}

/// Total del proyecto. Se limitan los *límites* de CPU y memoria (lo máximo
/// que pueden usar sus réplicas), el espacio en volúmenes y la cantidad de pods.
/// Topes de cantidad de objetos por proyecto. Las réplicas ya tienen cuota, pero
/// una app con 0 réplicas no cuenta: sin estos topes alguien podría crear miles
/// de recursos y cargar al cluster. Son holgados para un uso normal.
const OBJECT_LIMITS: &[(&str, &str)] = &[
    ("count/apps.paas.dev", "50"),
    ("count/databases.paas.dev", "10"),
    ("count/builds.paas.dev", "500"), // se guardan 10 por app
    ("services", "70"),
    ("secrets", "100"),
    ("persistentvolumeclaims", "10"),
];

pub fn resource_quota(namespace: &str, quota: &Quota) -> ResourceQuota {
    let pods = quota.pods.to_string();
    let mut hard = quantities(&[
        ("limits.cpu", &quota.cpu),
        ("limits.memory", &quota.memory),
        ("requests.storage", &quota.storage),
        ("pods", &pods),
    ]);
    hard.extend(quantities(OBJECT_LIMITS));
    ResourceQuota {
        metadata: meta(namespace),
        spec: Some(ResourceQuotaSpec {
            hard: Some(hard),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Aplica LimitRange y ResourceQuota (idempotente). La LimitRange va primero:
/// con una cuota de límites, un pod sin límites sería rechazado.
pub async fn apply_policies(client: &Client, namespace: &str, quota: &Quota) -> kube::Result<()> {
    let apply = PatchParams::apply("paas-api").force();
    Api::<LimitRange>::namespaced(client.clone(), namespace)
        .patch(POLICY_NAME, &apply, &Patch::Apply(limit_range(namespace)))
        .await?;
    Api::<ResourceQuota>::namespaced(client.clone(), namespace)
        .patch(
            POLICY_NAME,
            &apply,
            &Patch::Apply(resource_quota(namespace, quota)),
        )
        .await?;
    Ok(())
}

/// Uso y límites actuales de la cuota (`None` si todavía no tiene).
pub async fn quota_status(
    client: &Client,
    namespace: &str,
) -> kube::Result<Option<k8s_openapi::api::core::v1::ResourceQuotaStatus>> {
    Ok(Api::<ResourceQuota>::namespaced(client.clone(), namespace)
        .get_opt(POLICY_NAME)
        .await?
        .and_then(|q| q.status))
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

    #[test]
    fn quota_limits_cpu_memory_storage_and_pods() {
        let q = Quota {
            cpu: "4".into(),
            memory: "4Gi".into(),
            storage: "10Gi".into(),
            pods: 20,
        };
        let hard = resource_quota("acme-shop", &q).spec.unwrap().hard.unwrap();
        assert_eq!(hard["limits.cpu"].0, "4");
        assert_eq!(hard["limits.memory"].0, "4Gi");
        assert_eq!(hard["requests.storage"].0, "10Gi");
        assert_eq!(hard["pods"].0, "20");
        // También limita cuántas apps y bases se pueden crear.
        assert_eq!(hard["count/apps.paas.dev"].0, "50");
        assert_eq!(hard["count/databases.paas.dev"].0, "10");
    }

    #[test]
    fn containers_get_defaults_and_a_maximum() {
        let item = &limit_range("acme-shop").spec.unwrap().limits[0];
        assert_eq!(item.type_, "Container");
        assert_eq!(item.default.as_ref().unwrap()["memory"].0, "512Mi");
        assert_eq!(item.max.as_ref().unwrap()["cpu"].0, "2");
    }
}
