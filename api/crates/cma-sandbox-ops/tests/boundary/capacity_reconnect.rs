use std::{cell::RefCell, future::ready};

use cma_sandbox_ops::agent_worker::{
    capacity_reconnect::reconnect_retained_capacity,
    capacity_reconnect_rules::{CapacityReconnectEvidence, ReconnectAction},
    capacity_restart::route_retained_capacity,
};
use layer2_core::{
    sandbox::agent_capacity_recovery::{
        ports::{CommitOutcome, RecoveryError},
        state::{RecoveryPhase, RecoveryRequest},
    },
    AgentId,
};

use super::capacity_recovery::recovery_fixture;

#[tokio::test]
async fn only_completed_carrier_calls_recovery_with_the_same_request() {
    let calls = RefCell::new(Vec::new());
    let accept = |request| {
        calls.borrow_mut().push(request);
        ready(Ok(CommitOutcome::KnownAbort))
    };
    let ordinary = reconnect_retained_capacity(
        CapacityReconnectEvidence::Ordinary {
            expected_revision: 7,
        },
        accept,
    )
    .await
    .unwrap();
    assert_eq!(
        ordinary,
        ReconnectAction::Ordinary {
            expected_revision: 7
        }
    );
    let deferred = reconnect_retained_capacity(CapacityReconnectEvidence::Deferred, accept)
        .await
        .unwrap();
    assert_eq!(deferred, ReconnectAction::Deferred);
    assert!(calls.borrow().is_empty());

    let request = RecoveryRequest {
        agent_id: AgentId("agt_fixture".to_owned()),
        creation_key: "creation".to_owned(),
        creation_fingerprint: "a".repeat(64),
        failure_seq: 5,
        requested_at: "2026-01-01T00:00:00Z".to_owned(),
    };
    let aborted = reconnect_retained_capacity(
        CapacityReconnectEvidence::Completed(request.clone()),
        accept,
    )
    .await
    .unwrap();
    assert_eq!(aborted, ReconnectAction::Deferred);
    assert_eq!(calls.into_inner(), vec![request]);
}

#[tokio::test]
async fn only_recorded_completion_reports_recovery() {
    let (_, mut work) = recovery_fixture();
    let request = work.request.clone();
    let evidence = || CapacityReconnectEvidence::Completed(request.clone());
    assert_eq!(
        reconnect_retained_capacity(evidence(), |_| ready(Ok(CommitOutcome::Unknown))).await,
        Ok(ReconnectAction::Deferred),
    );
    assert_eq!(
        reconnect_retained_capacity(evidence(), |_| ready(Err(RecoveryError::Conflict))).await,
        Err(RecoveryError::Conflict),
    );
    assert_eq!(
        reconnect_retained_capacity(evidence(), |_| {
            ready(Ok(CommitOutcome::Recorded(work.clone())))
        })
        .await,
        Ok(ReconnectAction::Deferred),
    );
    assert_eq!(
        reconnect_retained_capacity(evidence(), |_| ready(Ok(CommitOutcome::KnownAbort))).await,
        Ok(ReconnectAction::Deferred),
    );
    for phase in [
        RecoveryPhase::Admitted,
        RecoveryPhase::Attaching,
        RecoveryPhase::Superseded,
    ] {
        work.phase = phase;
        assert_eq!(
            reconnect_retained_capacity(evidence(), |_| {
                ready(Ok(CommitOutcome::Recorded(work.clone())))
            })
            .await,
            Ok(ReconnectAction::Deferred),
            "{phase:?}",
        );
    }
    work.phase = RecoveryPhase::Completed;
    assert_eq!(
        reconnect_retained_capacity(evidence(), |_| ready(Ok(CommitOutcome::Recorded(work)))).await,
        Ok(ReconnectAction::Recovered),
    );
}

#[tokio::test]
async fn raw_capacity_discovery_is_read_once_before_accepted_work() {
    let (_, mut completed) = recovery_fixture();
    completed.phase = RecoveryPhase::Completed;
    let original = completed.request.clone();
    let calls = RefCell::new(Vec::new());

    assert_eq!(
        route_retained_capacity(
            async {
                calls.borrow_mut().push("read");
                Err(RecoveryError::Conflict)
            },
            |_| async { panic!("discovery failed before an accepted request") },
        )
        .await,
        Err(RecoveryError::Conflict),
    );
    assert_eq!(*calls.borrow(), ["read"]);

    for (discovered, expected) in [
        (
            CapacityReconnectEvidence::Ordinary {
                expected_revision: 99,
            },
            ReconnectAction::Ordinary {
                expected_revision: 99,
            },
        ),
        (
            CapacityReconnectEvidence::Deferred,
            ReconnectAction::Deferred,
        ),
    ] {
        calls.borrow_mut().clear();
        let routed = route_retained_capacity(
            async {
                calls.borrow_mut().push("read");
                Ok(discovered)
            },
            |_| async { panic!("direct route has no accepted request") },
        )
        .await;
        assert_eq!(routed, Ok(expected));
        assert_eq!(*calls.borrow(), ["read"]);
    }

    calls.borrow_mut().clear();
    let routed = route_retained_capacity(
        async {
            calls.borrow_mut().push("read");
            Ok(CapacityReconnectEvidence::Completed(original.clone()))
        },
        |request| {
            assert_eq!(request, original);
            calls.borrow_mut().push("run");
            ready(Ok(CommitOutcome::Recorded(completed)))
        },
    )
    .await;
    assert_eq!(routed, Ok(ReconnectAction::Recovered));
    assert_eq!(calls.into_inner(), ["read", "run"]);
}
