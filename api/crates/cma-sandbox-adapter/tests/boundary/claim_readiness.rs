use cma_sandbox_adapter::claim_readiness::{
    self, pending_schedule, terminal_waiting_reason, wait_with_recheck, ClaimReadinessError,
    NativeClaimGuardReason, Sample, BUDGET, HOME_RECHECK_BUDGET, POLL,
};
use cma_sandbox_adapter::claim_readiness_policy::{create_readiness_route, CreateReadinessRoute};
use cma_sandbox_adapter::model_pod_binding::PodBinding;
use k8s_openapi::api::core::v1::Pod;
use kube::api::DynamicObject;
use serde_json::json;
use std::{cell::Cell, time::Duration};
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    Claim(NativeClaimGuardReason),
    Invalid,
}

impl ClaimReadinessError for Refusal {
    fn refused(reason: NativeClaimGuardReason) -> Self {
        Self::Claim(reason)
    }
    fn reason(&self) -> Option<NativeClaimGuardReason> {
        match self {
            Self::Claim(reason) => Some(*reason),
            Self::Invalid => None,
        }
    }
    fn rejected(_: &'static str) -> Self {
        Self::Invalid
    }
    fn unavailable(&self) -> bool {
        false
    }
    fn at_capacity(&self) -> bool {
        false
    }
}

fn pod(phase: &str, reason: &str, count: i32) -> Pod {
    serde_json::from_value(json!({
        "metadata":{"name":"pod","uid":"pod-uid"},
        "spec":{"containers":[{"name":"runtime"}]},
        "status":{"phase":phase, "conditions":[{"type":"PodScheduled","status":"False","reason":"Unschedulable"}],
            "containerStatuses":[{"name":"runtime","ready":false,"image":"fixture","imageID":"fixture",
                "restartCount":count,"state":{"waiting":{"reason":reason}}}]},
    })).unwrap()
}

fn member() -> DynamicObject {
    serde_json::from_value(
        json!({"apiVersion":"agents.x-k8s.io/v1beta1", "kind":"Sandbox",
        "metadata":{"name":"member","uid":"member-uid"}}),
    )
    .unwrap()
}

fn sample(count: i32) -> Result<Sample, Refusal> {
    claim_readiness::sample(
        &member(),
        &pod("Running", "Starting", count),
        |_| false,
        |_, _| -> Result<PodBinding, Refusal> { panic!() },
    )
}

#[test]
fn native_create_readiness_uses_the_guard_switch_and_reflector() {
    for (guard_enabled, has_reflector, expected) in [
        (false, false, CreateReadinessRoute::Ordinary),
        (false, true, CreateReadinessRoute::Ordinary),
        (true, true, CreateReadinessRoute::GuardedWatch),
        (true, false, CreateReadinessRoute::GuardedGet),
    ] {
        assert_eq!(
            create_readiness_route(guard_enabled, has_reflector),
            expected
        );
    }
}

#[test]
fn native_claim_readiness_preserves_scheduler_evidence() {
    let mut pending = pod("Pending", "Starting", 0);
    assert!(pending_schedule(&pending).is_some());
    assert!(claim_readiness::unschedulable_condition(&member(), &pending).is_some());
    pending.spec.as_mut().unwrap().node_name = Some("placed".to_owned());
    assert!(pending_schedule(&pending).is_none());
    assert!(pending_schedule(&pod("Running", "Starting", 0)).is_none());
    let mut deleting = member();
    deleting.metadata.deletion_timestamp =
        serde_json::from_value(json!("2026-12-31T20:00:00Z")).unwrap();
    assert!(
        claim_readiness::unschedulable_condition(&deleting, &pod("Pending", "Starting", 0))
            .is_none()
    );
    for tag in [
        "CrashLoopBackOff",
        "ImagePullBackOff",
        "ErrImagePull",
        "CreateContainerConfigError",
        "InvalidImageName",
    ] {
        assert_eq!(terminal_waiting_reason(&pod("Running", tag, 1)), Some(tag));
    }
    assert_eq!(
        terminal_waiting_reason(&pod("Running", "Starting", 1)),
        None
    );
}

#[test]
fn claim_readiness_selects_first_matching_provider_row() {
    let mut observed = pod("Pending", "CrashLoopBackOff", 0);
    let status = observed.status.as_mut().unwrap();
    let conditions = status.conditions.as_mut().unwrap();
    conditions[0].message = Some("first matching condition".into());
    let mut later = conditions[0].clone();
    later.message = Some("later matching condition".into());
    conditions.push(later);

    let mut ignored = conditions[0].clone();
    ignored.status = "True".into();
    ignored.message = Some("nonmatching condition".into());
    conditions.insert(0, ignored);
    let mut wrong_kind = conditions[1].clone();
    wrong_kind.type_ = "Ready".into();
    conditions.insert(0, wrong_kind);

    let containers = status.container_statuses.as_mut().unwrap();
    let mut later = containers[0].clone();
    later
        .state
        .as_mut()
        .unwrap()
        .waiting
        .as_mut()
        .unwrap()
        .reason = Some("ImagePullBackOff".into());
    containers.push(later);
    let mut other = containers[1].clone();
    other.name = "sidecar".into();
    containers.insert(0, other);

    assert_eq!(
        pending_schedule(&observed).and_then(|condition| condition.message.as_deref()),
        Some("first matching condition"),
    );
    assert_eq!(terminal_waiting_reason(&observed), Some("CrashLoopBackOff"));

    let status = observed.status.as_mut().unwrap();
    status.conditions.as_mut().unwrap().truncate(2);
    status.container_statuses.as_mut().unwrap().truncate(1);
    assert!(pending_schedule(&observed).is_none());
    assert!(terminal_waiting_reason(&observed).is_none());
}

#[tokio::test(start_paused = true)]
async fn native_claim_readiness_preserves_restart_and_deadline() {
    let start = Instant::now();
    let reads = Cell::new(0);
    let reached = wait_with_recheck(
        "fixture",
        Some(start + BUDGET + HOME_RECHECK_BUDGET),
        || async {
            match reads.replace(reads.get() + 1) {
                0 => sample(1),
                1 => std::future::pending().await,
                _ => sample(2),
            }
        },
    )
    .await;
    assert!(matches!(
        reached,
        Err(Refusal::Claim(NativeClaimGuardReason::Restarting))
    ));
    assert_eq!(reads.get(), 3);
    assert_eq!(start.elapsed(), BUDGET);

    let start = Instant::now();
    let reads = Cell::new(0);
    let expired = wait_with_recheck("fixture", Some(start + BUDGET), || async {
        reads.set(reads.get() + 1);
        std::future::pending::<Result<Sample, Refusal>>().await
    })
    .await;
    assert!(matches!(
        expired,
        Err(Refusal::Claim(NativeClaimGuardReason::TimedOut))
    ));
    assert_eq!(reads.get(), 1);
    assert_eq!(start.elapsed(), BUDGET);
    assert_eq!(POLL, Duration::from_millis(100));
}

#[test]
fn readiness_checked_outcomes_keep_the_original_payloads() {
    use cma_sandbox_adapter::claim_readiness_policy::*;

    assert!(matches!(
        claim_waiting_failure(false, false, Some("CrashLoopBackOff")),
        ClaimWaiting::CrashLoop
    ));
    assert!(matches!(
        claim_waiting_failure(false, false, Some("ImagePullBackOff")),
        ClaimWaiting::ContainerBlocked
    ));
    assert!(matches!(
        claim_waiting_failure(false, true, Some("CrashLoopBackOff")),
        ClaimWaiting::None
    ));
    assert_eq!(claim_live_terminal_reason(true, "ImagePullBackOff"), None);
    assert_eq!(
        claim_live_terminal_reason(false, "ImagePullBackOff"),
        Some("ImagePullBackOff")
    );
    assert_eq!(
        claim_binding_observation::<u8, _>(Err(ClaimObservationError::Unavailable(
            "original read unavailable"
        ))),
        Ok(None)
    );
    assert_eq!(
        claim_binding_observation::<u8, _>(Err(ClaimObservationError::Capacity(
            "original capacity"
        ))),
        Err("original capacity")
    );
    assert!(claim_recheck_inactive(true, Some(1)));
    assert!(!claim_recheck_inactive(true, Some(0)));
    assert!(!claim_recheck_inactive(false, Some(1)));
    assert_eq!(claim_recheck_on_time(Some(8), Some(0)), None);
    assert_eq!(claim_recheck_on_time(Some(8), Some(1)), Some(8));

    let initial = Err::<u8, _>("initial timeout");
    assert!(matches!(
        claim_recheck_decision(initial, None),
        ClaimRecheckDecision::Timeout(Err("initial timeout"))
    ));
    assert!(matches!(
        claim_recheck_decision(initial, Some(ClaimRecheckObservation::Inactive)),
        ClaimRecheckDecision::Inactive
    ));
    assert!(matches!(
        claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Ok(Some(7))))),
        ClaimRecheckDecision::Ready(7)
    ));
    assert!(matches!(
        claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Ok(None)))),
        ClaimRecheckDecision::Pending
    ));
    for error in [
        ClaimObservationError::Unavailable("new unavailable"),
        ClaimObservationError::Capacity("new capacity"),
    ] {
        assert!(matches!(
            claim_recheck_decision(initial, Some(ClaimRecheckObservation::Binding(Err(error)))),
            ClaimRecheckDecision::Unavailable(Err("initial timeout"))
        ));
    }
    assert!(matches!(
        claim_recheck_decision(
            initial,
            Some(ClaimRecheckObservation::Binding(Err(
                ClaimObservationError::Other("new refusal")
            )))
        ),
        ClaimRecheckDecision::Refused("new refusal")
    ));
}
