//! Calcula el `status` de una App a partir del Deployment y del diagnóstico
//! de sus réplicas (ver `diagnose`).

use k8s_openapi::api::apps::v1::Deployment;
use paas_core::{App, AppIssue, AppPhase, AppStatus};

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

    let deadline_exceeded = st.conditions.unwrap_or_default().into_iter().find(|c| {
        c.type_ == "Progressing" && c.reason.as_deref() == Some("ProgressDeadlineExceeded")
    });

    let (phase, issue, message) = if desired == 0 {
        (AppPhase::Stopped, None, None)
    } else if let Some(d) = diagnosis {
        // Un problema reconocido manda: es lo que el usuario necesita saber.
        (AppPhase::Failed, Some(d.issue), Some(d.detail))
    } else if let Some(cond) = deadline_exceeded {
        (
            AppPhase::Failed,
            Some(AppIssue::DeployTimeout),
            cond.message,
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
}
