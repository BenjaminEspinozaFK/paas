//! Calcula el `status` de una App a partir del Deployment y del diagnóstico
//! de sus réplicas (ver `diagnose`).

use k8s_openapi::api::apps::v1::Deployment;
use paas_core::{App, AppIssue, AppPhase, AppStatus, SLEEPING_ANNOTATION, SUSPENDED_ANNOTATION};

use crate::diagnose::Diagnosis;

pub fn compute(
    app: &App,
    deployment: &Deployment,
    url: String,
    diagnosis: Option<Diagnosis>,
    restarts: i32,
) -> AppStatus {
    let desired = app.spec.replicas;
    let st = deployment.status.clone().unwrap_or_default();
    let ready = st.ready_replicas.unwrap_or(0);
    let updated = st.updated_replicas.unwrap_or(0);
    let total = st.replicas.unwrap_or(0);

    // ¿Kubernetes ya procesó la última versión del Deployment?
    let up_to_date =
        st.observed_generation.unwrap_or(0) >= deployment.metadata.generation.unwrap_or(0);

    let conditions = st.conditions.unwrap_or_default();
    let deadline_exceeded = conditions.iter().find(|c| {
        c.type_ == "Progressing" && c.reason.as_deref() == Some("ProgressDeadlineExceeded")
    });
    // Si Kubernetes ni siquiera pudo crear las réplicas (p. ej. por la cuota),
    // no hay pods que diagnosticar: el motivo está en el Deployment.
    let replica_failure = conditions
        .iter()
        .find(|c| c.type_ == "ReplicaFailure" && c.status == "True")
        .map(|c| {
            let message = c.message.clone().unwrap_or_default();
            let issue = if message.contains("exceeded quota") || message.contains("maximum") {
                AppIssue::QuotaExceeded
            } else {
                AppIssue::ConfigError
            };
            Diagnosis {
                issue,
                detail: message,
            }
        });

    let annotations = kube::ResourceExt::annotations(app);
    let (phase, issue, message) = if annotations.contains_key(SUSPENDED_ANNOTATION) {
        (AppPhase::Suspended, None, None)
    } else if annotations.contains_key(SLEEPING_ANNOTATION) {
        (AppPhase::Sleeping, None, None)
    } else if desired == 0 {
        (AppPhase::Stopped, None, None)
    } else if let Some(d) = diagnosis.or(replica_failure) {
        // Un problema reconocido manda: es lo que el usuario necesita saber.
        // Excepción: al tope de la cuota pero con réplicas atendiendo, la app
        // funciona; el aviso explica por qué no están todas las que pidió.
        let phase = if d.issue == AppIssue::QuotaExceeded && ready > 0 {
            AppPhase::Running
        } else {
            AppPhase::Failed
        };
        (phase, Some(d.issue), Some(d.detail))
    } else if let Some(cond) = deadline_exceeded {
        (
            AppPhase::Failed,
            Some(AppIssue::DeployTimeout),
            cond.message.clone(),
        )
    } else if up_to_date && updated >= desired && ready >= desired && total == desired {
        (AppPhase::Running, None, None)
    } else {
        (
            AppPhase::Deploying,
            None,
            Some(format!("{ready}/{desired} replicas ready")),
        )
    };

    AppStatus {
        phase: Some(phase),
        url: Some(url),
        ready_replicas: ready,
        issue,
        message,
        restarts,
        observed_generation: app.metadata.generation,
        latest_build: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::apps::v1::{DeploymentCondition, DeploymentStatus};
    use paas_core::AppSpec;

    fn app(replicas: i32) -> App {
        let spec = AppSpec {
            image: "x".into(),
            source: None,
            port: 80,
            replicas,
            env: vec![],
            host: None,
            restarted_at: None,
            database: None,
            routes: vec![],
            auto_sleep: false,
        };
        App::new("web", spec)
    }

    fn deploy(ready: i32, updated: i32, total: i32) -> Deployment {
        let mut d = Deployment::default();
        d.metadata.generation = Some(2);
        d.status = Some(DeploymentStatus {
            observed_generation: Some(2),
            ready_replicas: Some(ready),
            updated_replicas: Some(updated),
            replicas: Some(total),
            ..Default::default()
        });
        d
    }

    #[test]
    fn running_when_all_replicas_ready() {
        let s = compute(&app(2), &deploy(2, 2, 2), "u".into(), None, 0);
        assert_eq!(s.phase, Some(AppPhase::Running));
        assert_eq!(s.ready_replicas, 2);
    }

    #[test]
    fn deploying_while_rolling_out() {
        let s = compute(&app(2), &deploy(1, 2, 3), "u".into(), None, 0);
        assert_eq!(s.phase, Some(AppPhase::Deploying));
    }

    #[test]
    fn stopped_with_zero_replicas() {
        let s = compute(&app(0), &deploy(0, 0, 0), "u".into(), None, 0);
        assert_eq!(s.phase, Some(AppPhase::Stopped));
    }

    #[test]
    fn failed_when_deadline_exceeded() {
        let mut d = deploy(0, 1, 1);
        d.status.as_mut().unwrap().conditions = Some(vec![DeploymentCondition {
            type_: "Progressing".into(),
            status: "False".into(),
            reason: Some("ProgressDeadlineExceeded".into()),
            message: Some("timed out".into()),
            ..Default::default()
        }]);
        let s = compute(&app(1), &d, "u".into(), None, 0);
        assert_eq!(s.phase, Some(AppPhase::Failed));
        assert_eq!(s.issue, Some(AppIssue::DeployTimeout));
        assert_eq!(s.message.as_deref(), Some("timed out"));
    }

    #[test]
    fn diagnosis_marks_app_as_failed() {
        let diagnosis = Diagnosis {
            issue: AppIssue::ImagePullFailed,
            detail: "not found".into(),
        };
        let s = compute(&app(1), &deploy(0, 1, 1), "u".into(), Some(diagnosis), 0);
        assert_eq!(s.phase, Some(AppPhase::Failed));
        assert_eq!(s.issue, Some(AppIssue::ImagePullFailed));
        assert_eq!(s.message.as_deref(), Some("not found"));
    }

    #[test]
    fn stopped_apps_ignore_leftover_issues() {
        let diagnosis = Diagnosis {
            issue: AppIssue::CrashLooping,
            detail: String::new(),
        };
        let s = compute(&app(0), &deploy(0, 0, 0), "u".into(), Some(diagnosis), 3);
        assert_eq!(s.phase, Some(AppPhase::Stopped));
        assert_eq!(s.issue, None);
        assert_eq!(s.restarts, 3);
    }

    #[test]
    fn quota_exceeded_is_explained() {
        let at_quota = |ready: i32| {
            let mut d = deploy(ready, ready, ready);
            d.status.as_mut().unwrap().conditions = Some(vec![DeploymentCondition {
                type_: "ReplicaFailure".into(),
                status: "True".into(),
                reason: Some("FailedCreate".into()),
                message: Some("pods \"web-1\" is forbidden: exceeded quota: paas-limits, requested: limits.cpu=500m".into()),
                ..Default::default()
            }]);
            compute(&app(3), &d, "u".into(), None, 0)
        };
        // Ninguna réplica cabe: la app no funciona.
        let none = at_quota(0);
        assert_eq!(none.phase, Some(AppPhase::Failed));
        assert_eq!(none.issue, Some(AppIssue::QuotaExceeded));
        // Caben algunas: la app atiende, con el aviso de por qué no están todas.
        let some = at_quota(1);
        assert_eq!(some.phase, Some(AppPhase::Running));
        assert_eq!(some.issue, Some(AppIssue::QuotaExceeded));
    }

    #[test]
    fn suspended_and_sleeping_apps_keep_their_desired_replicas() {
        let mut a = app(3);
        a.metadata.annotations =
            Some([(SUSPENDED_ANNOTATION.to_string(), "expired".to_string())].into());
        assert_eq!(paas_core::effective_replicas(&a), 0);
        assert_eq!(a.spec.replicas, 3, "lo pedido por el usuario no cambia");
        assert_eq!(
            compute(&a, &deploy(0, 0, 0), "u".into(), None, 0).phase,
            Some(AppPhase::Suspended)
        );

        a.metadata.annotations = Some([(SLEEPING_ANNOTATION.to_string(), "t".to_string())].into());
        assert_eq!(paas_core::effective_replicas(&a), 0);
        assert_eq!(
            compute(&a, &deploy(0, 0, 0), "u".into(), None, 0).phase,
            Some(AppPhase::Sleeping)
        );
    }
}
