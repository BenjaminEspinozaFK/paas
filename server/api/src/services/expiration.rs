//! Expiración de organizaciones y proyectos (p. ej. el fin de un semestre).
//!
//! Al vencer, sus Apps y bases se *suspenden*: el operator las deja en 0
//! réplicas, pero nada se borra (ni datos, ni configuración). Si un admin
//! extiende la fecha, vuelven a encenderse solas. Mientras está vencido, el
//! proyecto se puede ver y borrar, pero no cambiar.

use kube::api::{ListParams, Patch, PatchParams};
use kube::{Api, ResourceExt};
use paas_core::{App, Database, SUSPENDED_ANNOTATION};
use serde::Deserialize;
use serde_json::json;
use time::OffsetDateTime;
use tracing::{info, warn};

use crate::domain::{OrgAccess, Project, Role, User};
use crate::error::AppResult;
use crate::repositories::{orgs as org_repo, projects as project_repo};
use crate::services::{orgs, projects};
use crate::state::AppState;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetExpiration {
    /// RFC 3339, o `null` para que no venza.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub expires_at: Option<OffsetDateTime>,
}

/// ¿Ya pasó la primera de estas fechas? (la del proyecto y la de su organización)
pub fn is_past(project: Option<OffsetDateTime>, org: Option<OffsetDateTime>) -> bool {
    let now = OffsetDateTime::now_utc();
    [project, org].into_iter().flatten().any(|at| at <= now)
}

/// Fecha de término de la organización (solo el owner: define la vida de todo).
pub async fn set_org(
    state: &AppState,
    user: &User,
    org: &str,
    input: SetExpiration,
) -> AppResult<OrgAccess> {
    let org = orgs::access(state, user, org, Role::Owner).await?;
    org_repo::set_expiration(&state.db, org.id, input.expires_at).await?;
    sync(state).await?;
    orgs::access(state, user, &org.slug, Role::Owner).await
}

/// Fecha de término de un proyecto (admins de la organización).
pub async fn set_project(
    state: &AppState,
    user: &User,
    org: &str,
    project: &str,
    input: SetExpiration,
) -> AppResult<Project> {
    let (_, found) = projects::access(state, user, org, project, Role::Admin).await?;
    project_repo::set_expiration(&state.db, found.id, input.expires_at).await?;
    sync(state).await?;
    projects::get(state, user, org, project).await
}

/// Pone o quita la anotación de suspensión en un recurso, si hace falta.
async fn mark<K>(api: &Api<K>, obj: &K, expired: bool) -> kube::Result<bool>
where
    K: kube::Resource + Clone + serde::de::DeserializeOwned + std::fmt::Debug,
{
    if obj.annotations().contains_key(SUSPENDED_ANNOTATION) == expired {
        return Ok(false);
    }
    let value = if expired {
        json!("expired")
    } else {
        json!(null)
    };
    let patch = json!({ "metadata": { "annotations": { SUSPENDED_ANNOTATION: value } } });
    api.patch(
        &obj.name_any(),
        &PatchParams::default(),
        &Patch::Merge(&patch),
    )
    .await?;
    Ok(true)
}

/// Lleva el cluster al estado de las fechas: suspende lo vencido y reactiva lo
/// extendido. Idempotente; corre al arrancar, periódicamente y al cambiar fechas.
pub async fn sync(state: &AppState) -> AppResult<usize> {
    let mut changed = 0;
    for (namespace, expired) in project_repo::expiry_states(&state.db).await? {
        let apps: Api<App> = Api::namespaced(state.kube.clone(), &namespace);
        let dbs: Api<Database> = Api::namespaced(state.kube.clone(), &namespace);
        let result: kube::Result<()> = async {
            for app in apps.list(&ListParams::default()).await?.items {
                changed += usize::from(mark(&apps, &app, expired).await?);
            }
            for db in dbs.list(&ListParams::default()).await?.items {
                changed += usize::from(mark(&dbs, &db, expired).await?);
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            warn!(%namespace, error = %e, "no se pudo aplicar la expiración");
        }
    }
    if changed > 0 {
        info!(cambios = changed, "expiración aplicada");
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Duration;

    #[test]
    fn the_earliest_date_wins() {
        let now = OffsetDateTime::now_utc();
        let past = Some(now - Duration::hours(1));
        let future = Some(now + Duration::days(30));
        assert!(!is_past(None, None));
        assert!(!is_past(future, future));
        assert!(is_past(past, future), "vence el proyecto");
        assert!(is_past(future, past), "vence la organización");
        assert!(is_past(None, past));
    }
}
