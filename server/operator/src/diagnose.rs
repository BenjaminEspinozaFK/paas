//! Diagnóstico: reconoce por qué las réplicas de una App no funcionan.
//!
//! Kubernetes reporta los problemas con términos técnicos repartidos por
//! varios campos (`ImagePullBackOff`, `CrashLoopBackOff`, `OOMKilled`…).
//! Aquí se traducen a un `AppIssue` estable, que la UI explica en lenguaje
//! humano. Es una función pura: recibe pods y la hora actual, sin llamar al cluster.

use k8s_openapi::api::core::v1::{ContainerStatus, Pod};
use k8s_openapi::jiff::Timestamp;
use paas_core::AppIssue;

/// Segundos que una réplica puede estar corriendo sin aceptar conexiones en
/// su puerto antes de considerarlo un problema (las apps tardan en arrancar).
pub const PORT_GRACE_SECONDS: i64 = 45;

#[derive(Debug, Clone, PartialEq)]
pub struct Diagnosis {
    pub issue: AppIssue,
    /// Detalle técnico (mensaje de Kubernetes, código de salida…).
    pub detail: String,
}

/// Total de reinicios de los contenedores de la App.
pub fn restarts(pods: &[Pod]) -> i32 {
    pods.iter()
        .flat_map(app_containers)
        .map(|c| c.restart_count)
        .sum()
}

fn app_containers(pod: &Pod) -> impl Iterator<Item = &ContainerStatus> {
    pod.status
        .iter()
        .flat_map(|s| s.container_statuses.iter().flatten())
}

/// Una regla de diagnóstico: mira un pod (con el puerto y la hora actual).
type Check = fn(&Pod, i32, Timestamp) -> Option<Diagnosis>;

/// Primer problema encontrado entre las réplicas, del más al menos grave.
pub fn diagnose(pods: &[Pod], port: i32, now: Timestamp) -> Option<Diagnosis> {
    let checks: [Check; 6] = [
        image_pull,
        config_error,
        out_of_memory,
        crash_looping,
        unschedulable,
        port_not_listening,
    ];
    // Revisamos todas las réplicas con cada regla antes de pasar a la siguiente,
    // para informar siempre el problema más grave.
    checks
        .iter()
        .find_map(|check| pods.iter().find_map(|pod| check(pod, port, now)))
}

fn diagnosis(issue: AppIssue, detail: impl Into<String>) -> Option<Diagnosis> {
    Some(Diagnosis {
        issue,
        detail: detail.into(),
    })
}

fn waiting_reason(c: &ContainerStatus) -> Option<(&str, &str)> {
    let waiting = c.state.as_ref()?.waiting.as_ref()?;
    Some((
        waiting.reason.as_deref().unwrap_or_default(),
        waiting.message.as_deref().unwrap_or_default(),
    ))
}

fn image_pull(pod: &Pod, _: i32, _: Timestamp) -> Option<Diagnosis> {
    app_containers(pod).find_map(|c| match waiting_reason(c)? {
        ("ErrImagePull" | "ImagePullBackOff" | "InvalidImageName", msg) => {
            diagnosis(AppIssue::ImagePullFailed, msg)
        }
        _ => None,
    })
}

fn config_error(pod: &Pod, _: i32, _: Timestamp) -> Option<Diagnosis> {
    app_containers(pod).find_map(|c| match waiting_reason(c)? {
        ("CreateContainerConfigError" | "CreateContainerError", msg) => {
            diagnosis(AppIssue::ConfigError, msg)
        }
        _ => None,
    })
}

fn out_of_memory(pod: &Pod, _: i32, _: Timestamp) -> Option<Diagnosis> {
    app_containers(pod).find_map(|c| {
        let killed = [c.state.as_ref(), c.last_state.as_ref()]
            .into_iter()
            .flatten()
            .filter_map(|s| s.terminated.as_ref())
            .any(|t| t.reason.as_deref() == Some("OOMKilled"));
        killed
            .then(|| {
                diagnosis(
                    AppIssue::OutOfMemory,
                    "container was killed for exceeding its memory limit (OOMKilled)",
                )
            })
            .flatten()
    })
}

/// Se cayó al menos una vez y todavía no está listo: se está cayendo.
/// (No esperamos varios reinicios: hay apps que tardan minutos en caerse,
/// por ejemplo cuando reintentan conectarse a una base de datos.)
fn crash_looping(pod: &Pod, _: i32, _: Timestamp) -> Option<Diagnosis> {
    app_containers(pod).find_map(|c| {
        let backing_off = matches!(waiting_reason(c), Some(("CrashLoopBackOff", _)));
        let last = c.last_state.as_ref().and_then(|s| s.terminated.as_ref());
        let crashed_and_not_back = c.restart_count >= 1 && last.is_some() && !c.ready;
        if !backing_off && !crashed_and_not_back {
            return None;
        }
        let detail = match last {
            Some(t) => format!(
                "exited with code {}{} after {} restarts",
                t.exit_code,
                t.reason
                    .as_deref()
                    .map(|r| format!(" ({r})"))
                    .unwrap_or_default(),
                c.restart_count
            ),
            None => format!("restarted {} times", c.restart_count),
        };
        diagnosis(AppIssue::CrashLooping, detail)
    })
}

fn unschedulable(pod: &Pod, _: i32, _: Timestamp) -> Option<Diagnosis> {
    pod.status
        .as_ref()?
        .conditions
        .iter()
        .flatten()
        .find(|c| {
            c.type_ == "PodScheduled"
                && c.status == "False"
                && c.reason.as_deref() == Some("Unschedulable")
        })
        .and_then(|c| {
            diagnosis(
                AppIssue::Unschedulable,
                c.message.clone().unwrap_or_default(),
            )
        })
}

/// Corre hace rato, sin reiniciarse, pero no pasa la prueba de conexión al puerto:
/// casi siempre la app escucha en otro puerto distinto al configurado.
fn port_not_listening(pod: &Pod, port: i32, now: Timestamp) -> Option<Diagnosis> {
    app_containers(pod).find_map(|c| {
        if c.ready || c.restart_count > 0 {
            return None;
        }
        let started = c.state.as_ref()?.running.as_ref()?.started_at.as_ref()?.0;
        let running_for = now.as_second() - started.as_second();
        (running_for > PORT_GRACE_SECONDS)
            .then(|| {
                diagnosis(
                    AppIssue::PortNotListening,
                    format!(
                        "running for {running_for}s but nothing accepts connections on port {port}"
                    ),
                )
            })
            .flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use k8s_openapi::api::core::v1::{
        ContainerState, ContainerStateRunning, ContainerStateTerminated, ContainerStateWaiting,
        PodCondition, PodStatus,
    };
    use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;

    fn now() -> Timestamp {
        Timestamp::from_second(1_000_000).unwrap()
    }

    fn pod_with(container: ContainerStatus) -> Pod {
        Pod {
            status: Some(PodStatus {
                container_statuses: Some(vec![container]),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn waiting(reason: &str, message: &str) -> ContainerStatus {
        ContainerStatus {
            name: "app".into(),
            state: Some(ContainerState {
                waiting: Some(ContainerStateWaiting {
                    reason: Some(reason.into()),
                    message: Some(message.into()),
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn running_since(seconds_ago: i64, ready: bool) -> ContainerStatus {
        ContainerStatus {
            name: "app".into(),
            ready,
            state: Some(ContainerState {
                running: Some(ContainerStateRunning {
                    started_at: Some(Time(
                        Timestamp::from_second(now().as_second() - seconds_ago).unwrap(),
                    )),
                }),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn issue_of(pods: &[Pod]) -> Option<AppIssue> {
        diagnose(pods, 8080, now()).map(|d| d.issue)
    }

    #[test]
    fn healthy_pods_have_no_issue() {
        assert_eq!(issue_of(&[pod_with(running_since(300, true))]), None);
        assert_eq!(issue_of(&[]), None);
    }

    #[test]
    fn detects_missing_image() {
        let pod = pod_with(waiting("ImagePullBackOff", "pull access denied"));
        let d = diagnose(&[pod], 8080, now()).unwrap();
        assert_eq!(d.issue, AppIssue::ImagePullFailed);
        assert_eq!(d.detail, "pull access denied");
    }

    #[test]
    fn detects_crash_loop_with_exit_code() {
        let mut c = waiting("CrashLoopBackOff", "back-off restarting");
        c.restart_count = 4;
        c.last_state = Some(ContainerState {
            terminated: Some(ContainerStateTerminated {
                exit_code: 1,
                reason: Some("Error".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        let d = diagnose(&[pod_with(c)], 8080, now()).unwrap();
        assert_eq!(d.issue, AppIssue::CrashLooping);
        assert_eq!(d.detail, "exited with code 1 (Error) after 4 restarts");
    }

    #[test]
    fn oom_wins_over_crash_loop() {
        let mut c = waiting("CrashLoopBackOff", "");
        c.restart_count = 5;
        c.last_state = Some(ContainerState {
            terminated: Some(ContainerStateTerminated {
                exit_code: 137,
                reason: Some("OOMKilled".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        assert_eq!(issue_of(&[pod_with(c)]), Some(AppIssue::OutOfMemory));
    }

    #[test]
    fn recovered_container_is_not_crash_looping() {
        let mut c = running_since(600, true);
        c.restart_count = 5;
        assert_eq!(issue_of(&[pod_with(c)]), None);
    }

    #[test]
    fn detects_wrong_port_only_after_grace_period() {
        let early = pod_with(running_since(PORT_GRACE_SECONDS - 5, false));
        assert_eq!(issue_of(&[early]), None);
        let late = pod_with(running_since(PORT_GRACE_SECONDS + 30, false));
        let d = diagnose(&[late], 3000, now()).unwrap();
        assert_eq!(d.issue, AppIssue::PortNotListening);
        assert!(d.detail.contains("port 3000"));
    }

    #[test]
    fn detects_unschedulable() {
        let pod = Pod {
            status: Some(PodStatus {
                conditions: Some(vec![PodCondition {
                    type_: "PodScheduled".into(),
                    status: "False".into(),
                    reason: Some("Unschedulable".into()),
                    message: Some("0/1 nodes are available: insufficient memory".into()),
                    ..Default::default()
                }]),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(issue_of(&[pod]), Some(AppIssue::Unschedulable));
    }

    #[test]
    fn counts_restarts_across_replicas() {
        let mut a = running_since(10, true);
        a.restart_count = 2;
        let mut b = running_since(10, true);
        b.restart_count = 1;
        assert_eq!(restarts(&[pod_with(a), pod_with(b)]), 3);
    }

    #[test]
    fn one_crash_without_recovery_is_crash_looping() {
        // Primer reinicio, corriendo de nuevo pero aún sin estar listo.
        let mut c = running_since(5, false);
        c.restart_count = 1;
        c.last_state = Some(ContainerState {
            terminated: Some(ContainerStateTerminated {
                exit_code: 1,
                reason: Some("Error".into()),
                ..Default::default()
            }),
            ..Default::default()
        });
        let d = diagnose(&[pod_with(c)], 8080, now()).unwrap();
        assert_eq!(d.issue, AppIssue::CrashLooping);
        assert_eq!(d.detail, "exited with code 1 (Error) after 1 restarts");
    }
}
