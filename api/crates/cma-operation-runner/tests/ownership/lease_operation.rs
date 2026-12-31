use cma_operation_runner::agent_ownership::{
    lease_operation::{
        acquisition_needs_reconciliation, acquisition_settlement, apply_receipt, bounded,
        lease_placement_allows_acquisition,
        lease_task_is_running, lease_write_receipt, replacement_acquisition,
        settled_acquisition_epoch, supersede_acquisition_receiver, unissued_acquisition,
        AcquisitionSettlement, LeasePlacementEvidence, LeaseStore, LeaseWrite, LeaseWriteKind,
        LeaseWriteOutcome, LeaseWriteReceipt, ReplacementAcquisition, UnissuedAcquisition,
        WriteOutcome,
    },
    MaintenancePolicy, Settlement,
    OwnershipLease, OwnershipToken,
};
use cma_sandbox_domain::{
    ownership::{Membership, OwnershipError},
    placement::AgentPlacementTarget,
};
use cma_types::{AgentId, SandboxId};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

#[tokio::test(start_paused = true)]
async fn bounded_store_reply_keeps_store_errors_distinct_from_elapsed() {
    use std::future::{pending, ready};

    assert_eq!(bounded(ready(Ok(7u64))).await, Ok(7));
    assert_eq!(
        bounded(ready(Err::<u64, _>(OwnershipError::Stale))).await,
        Err(OwnershipError::Stale)
    );
    let unavailable = OwnershipError::Unavailable("fixture store refused".into());
    assert_eq!(
        bounded(ready(Err::<u64, _>(unavailable.clone()))).await,
        Err(unavailable)
    );
    assert_eq!(
        bounded(pending::<Result<u64, _>>()).await,
        Err(OwnershipError::Unavailable(
            "ownership operation exceeded its deadline".into()
        ))
    );
}

#[test]
fn acquisition_readback_requires_an_uncertain_write() {
    use LeaseWriteOutcome::{Acquired, NotIssued, ReconciledAcquisition, Renewed, RenewalRefused};

    assert!(acquisition_needs_reconciliation(
        &LeaseWriteOutcome::<u8, u8, u8>::Uncertain(OwnershipError::Stale)
    ));
    for outcome in [
        NotIssued(OwnershipError::Stale),
        RenewalRefused(OwnershipError::Unavailable("reply lost".into())),
        ReconciledAcquisition(Some(4u8)),
        ReconciledAcquisition(None),
        Renewed(7u8),
        Acquired { started: 1u8, now_ms: 2, lease: Some(7u8) },
        Acquired { started: 1u8, now_ms: 2, lease: None },
    ] {
        assert!(!acquisition_needs_reconciliation(&outcome));
    }
    assert!(acquisition_needs_reconciliation(
        &LeaseWriteOutcome::<u8, u8, u8>::Uncertain(OwnershipError::Unavailable("reply lost".into()))
    ));
}

#[test]
fn replacement_acquisition_keeps_the_exact_observed_evidence() {
    type Observed = LeaseWriteOutcome<u8, u8, u8>;

    let grant = Observed::Acquired {
        started: 11,
        now_ms: 22,
        lease: Some(7),
    };
    assert!(matches!(
        replacement_acquisition(&grant),
        Some(ReplacementAcquisition::Granted {
            started: &11,
            now_ms: 22,
            lease: &7,
        })
    ));
    let reconciled = Observed::ReconciledAcquisition(Some(8));
    assert!(matches!(
        replacement_acquisition(&reconciled),
        Some(ReplacementAcquisition::Reconciled(&8))
    ));
    for without_candidate in [
        Observed::Acquired {
            started: 11,
            now_ms: 22,
            lease: None,
        },
        Observed::ReconciledAcquisition(None),
        Observed::Renewed(7),
        Observed::RenewalRefused(OwnershipError::Stale),
        Observed::NotIssued(OwnershipError::Stale),
        Observed::Uncertain(OwnershipError::Unavailable("readback pending".into())),
    ] {
        assert!(replacement_acquisition(&without_candidate).is_none());
    }
}

#[test]
fn acquisition_settlement_preserves_slot_and_receiver_evidence() {
    for (retained, receiver, remove_slot) in [
        (false, None, true),
        (true, None, false),
        (true, Some(Settlement::Released), true),
    ] {
        let outcome = LeaseWriteOutcome::<u8, u8, u8>::ReconciledAcquisition(None);
        assert!(matches!(
            acquisition_settlement(outcome, retained, receiver),
            AcquisitionSettlement::NoOwner { remove_slot: remove } if remove == remove_slot,
        ));
        let outcome = LeaseWriteOutcome::<u8, u8, u8>::NotIssued(OwnershipError::Stale);
        assert!(matches!(
            acquisition_settlement(outcome, retained, receiver),
            AcquisitionSettlement::NotIssued { error: OwnershipError::Stale, remove_slot }
                if remove_slot != retained,
        ));
    }

    for (error, policy, may_publish, draining, disposition) in [
        (OwnershipError::Stale, MaintenancePolicy::Legacy, false, None, UnissuedAcquisition::SampleDraining),
        (OwnershipError::Stale, MaintenancePolicy::Legacy, false, Some(true), UnissuedAcquisition::IgnoreDraining),
        (OwnershipError::Stale, MaintenancePolicy::ContainFailures, true, Some(true), UnissuedAcquisition::ReturnError),
        (OwnershipError::Unavailable("refused".into()), MaintenancePolicy::Legacy, false, None, UnissuedAcquisition::ReturnError),
        (OwnershipError::Unavailable("refused".into()), MaintenancePolicy::ContainFailures, true, None, UnissuedAcquisition::LogContained),
    ] {
        assert_eq!(unissued_acquisition(&error, policy, may_publish, draining), disposition);
    }

    let replaced = Settlement::Superseded { newer_epoch: 7 };
    assert_eq!(settled_acquisition_epoch(Some(replaced)), Some(7));
    assert_eq!(settled_acquisition_epoch(Some(Settlement::Released)), None);
    assert_eq!(supersede_acquisition_receiver(None, 7), None);
    assert_eq!(supersede_acquisition_receiver(Some(None), 7), Some(replaced));
    assert_eq!(supersede_acquisition_receiver(Some(Some(replaced)), 8), None);
}

#[test]
fn admitted_write_receipts_keep_uncertainty_and_refusal_distinct() {
    let acquisition = LeaseWriteKind::Acquisition((11, 22));
    let renewal = LeaseWriteKind::Renewal;
    assert_eq!(
        lease_write_receipt(acquisition, Some(Ok(Some(7u8)))),
        LeaseWriteReceipt::Acquired {
            sample: (11, 22),
            lease: Some(7)
        },
    );
    assert_eq!(
        lease_write_receipt::<u8, _>(acquisition, Some(Ok(None))),
        LeaseWriteReceipt::Acquired {
            sample: (11, 22),
            lease: None
        },
    );
    assert_eq!(
        lease_write_receipt::<u8, _>(acquisition, Some(Err(OwnershipError::Stale))),
        LeaseWriteReceipt::NotIssued(OwnershipError::Stale),
    );
    assert_eq!(
        lease_write_receipt::<u8, (i32, i32)>(renewal, Some(Ok(Some(7)))),
        LeaseWriteReceipt::Renewed(7),
    );
    assert_eq!(
        lease_write_receipt::<u8, _>(renewal, Some(Ok(None))),
        LeaseWriteReceipt::RenewalNotAdmitted,
    );
    assert_eq!(
        lease_write_receipt::<u8, _>(renewal, Some(Err(OwnershipError::Stale))),
        LeaseWriteReceipt::RenewalRefused(OwnershipError::Stale),
    );
    for kind in [acquisition, renewal] {
        let unavailable = OwnershipError::Unavailable("write receipt lost".into());
        assert_eq!(
            lease_write_receipt::<u8, _>(kind, Some(Err(unavailable.clone()))),
            LeaseWriteReceipt::Uncertain(unavailable),
        );
        assert_eq!(
            lease_write_receipt::<u8, _>(kind, None),
            LeaseWriteReceipt::TimedOut
        );
    }
    assert!(matches!(
        apply_receipt::<_, _, u8>(LeaseWriteReceipt::Acquired {
            sample: (11, 22),
            lease: Some(7u8),
        }),
        LeaseWriteOutcome::Acquired { started: 11, now_ms: 22, lease: Some(7) },
    ));
    assert!(matches!(
        apply_receipt::<u8, _, u8>(LeaseWriteReceipt::Renewed(7u8)),
        LeaseWriteOutcome::Renewed(7),
    ));
    assert!(matches!(
        apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::NotIssued(OwnershipError::IncompatibleProtocol)),
        LeaseWriteOutcome::NotIssued(OwnershipError::IncompatibleProtocol),
    ));
    assert!(matches!(
        apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::RenewalRefused(OwnershipError::Stale)),
        LeaseWriteOutcome::RenewalRefused(OwnershipError::Stale),
    ));
    assert!(matches!(
        apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::Uncertain(OwnershipError::Unavailable("lost reply".into()))),
        LeaseWriteOutcome::Uncertain(OwnershipError::Unavailable(message)) if message == "lost reply",
    ));
    assert!(matches!(
        apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::RenewalNotAdmitted),
        LeaseWriteOutcome::NotIssued(OwnershipError::Unavailable(message))
            if message == "renewal admission deadline exceeded",
    ));
    assert!(matches!(
        apply_receipt::<u8, u8, u8>(LeaseWriteReceipt::TimedOut),
        LeaseWriteOutcome::Uncertain(OwnershipError::Unavailable(message))
            if message == "admitted lease write remains unresolved",
    ));
}

#[test]
fn lease_placement_requires_the_exact_agent() {
    let found = |observed| LeasePlacementEvidence::Found {
        requested: "agent-a",
        observed,
    };
    assert!(lease_placement_allows_acquisition(found("agent-a")));
    assert!(!lease_placement_allows_acquisition(found("agent-a ")));
    assert!(!lease_placement_allows_acquisition(found("agent-b")));
    let missing = |parent_placement_available| LeasePlacementEvidence::Missing {
        parent_placement_available,
    };
    assert!(lease_placement_allows_acquisition(missing(false)));
    assert!(!lease_placement_allows_acquisition(missing(true)));
}

#[test]
fn lease_task_state_keeps_unobserved_completion_distinct() {
    for sample in [None, Some(false), Some(true)] {
        assert!(!lease_task_is_running(true, sample));
    }
    assert!(lease_task_is_running(false, None));
    assert!(lease_task_is_running(false, Some(false)));
    assert!(!lease_task_is_running(false, Some(true)));
}

struct RecordingStore {
    calls: Mutex<Vec<&'static str>>,
    target: Option<AgentPlacementTarget>,
    requires_parent: bool,
}

impl LeaseStore for RecordingStore {
    async fn membership(&self) -> Result<Membership, OwnershipError> {
        self.calls.lock().unwrap().push("membership");
        Ok(Membership {
            now_ms: 22,
            members: vec![],
        })
    }

    async fn placement_target(
        &self,
        agent: &AgentId,
    ) -> Result<Option<AgentPlacementTarget>, OwnershipError> {
        assert_eq!(agent.as_str(), "agent-a");
        self.calls.lock().unwrap().push("placement");
        Ok(self.target.clone())
    }

    fn has_parent_placement(&self) -> bool {
        self.calls.lock().unwrap().push("parent support");
        self.requires_parent
    }

    async fn acquire(
        &self,
        agent: &AgentId,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        assert_eq!(agent.as_str(), "agent-a");
        assert_eq!(instance, "manager");
        self.calls.lock().unwrap().push("acquire");
        Ok(None)
    }

    async fn acquire_target(
        &self,
        target: &AgentPlacementTarget,
        instance: &str,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        assert_eq!(target.agent_id.as_str(), "agent-a");
        assert_eq!(target.sandbox_id.as_str(), "sandbox");
        assert_eq!(instance, "manager");
        self.calls.lock().unwrap().push("acquire target");
        Ok(None)
    }

    async fn renew_for_custody(
        &self,
        _token: &OwnershipToken,
    ) -> Result<Option<OwnershipLease>, OwnershipError> {
        unreachable!("this fixture only exercises acquisition");
    }
}

#[tokio::test(start_paused = true)]
async fn lease_acquisition_resolves_placement_before_issuing_a_write() {
    let target = |agent: &str| AgentPlacementTarget {
        agent_id: AgentId(agent.into()),
        sandbox_id: SandboxId("sandbox".into()),
    };
    for (pinned, observed, requires_parent, expected, calls) in [
        (
            Some(target("agent-a")),
            None,
            true,
            true,
            &["membership", "acquire target"][..],
        ),
        (
            None,
            Some(target("agent-a")),
            true,
            true,
            &["membership", "placement", "acquire target"],
        ),
        (
            None,
            Some(target("agent-b")),
            true,
            false,
            &["membership", "placement"],
        ),
        (
            None,
            None,
            true,
            false,
            &["membership", "placement", "parent support"],
        ),
        (
            None,
            None,
            false,
            true,
            &["membership", "placement", "parent support", "acquire"],
        ),
    ] {
        let expected_target = pinned
            .as_ref()
            .or_else(|| {
                observed
                    .as_ref()
                    .filter(|target| target.agent_id.as_str() == "agent-a")
            })
            .cloned();
        let store = Arc::new(RecordingStore {
            calls: Mutex::new(vec![]),
            target: observed,
            requires_parent,
        });
        let started = Instant::now();
        let write = LeaseWrite::acquisition(
            Arc::clone(&store),
            AgentId("agent-a".into()),
            "manager".into(),
            pinned,
        );
        let result = write
            .join_until(started + Duration::from_secs(1))
            .await
            .unwrap();
        if expected {
            assert!(matches!(
                result,
                WriteOutcome::Acquired { started: actual, now_ms: 22, lease: None } if actual == started
            ));
        } else {
            assert!(matches!(
                result,
                WriteOutcome::NotIssued(OwnershipError::Stale)
            ));
        }
        assert_eq!(write.placement_target(), expected_target.as_ref());
        assert_eq!(*store.calls.lock().unwrap(), calls);
    }
}

#[tokio::test(start_paused = true)]
async fn lease_join_preserves_pending_and_aborted_custody() {
    let (reply, receive) = tokio::sync::oneshot::channel();
    let write = LeaseWrite::renewal_with(async move { receive.await.unwrap() });
    assert!(matches!(
        write.join_until(Instant::now()).await,
        Err(OwnershipError::Unavailable(ref detail)) if detail == "admitted lease write remains unresolved"
    ));
    assert!(write.running());
    assert!(reply.send(Ok(None)).is_ok());
    let until = Instant::now() + Duration::from_secs(1);
    assert!(matches!(
        write.join_until(until).await,
        Ok(WriteOutcome::NotIssued(OwnershipError::Unavailable(ref detail)))
            if detail == "renewal admission deadline exceeded"
    ));
    assert!(!write.running());

    let write = LeaseWrite::renewal_with(std::future::pending());
    write.abort_until(until).await.unwrap();
    assert!(matches!(
        write.completed(),
        Some(WriteOutcome::Uncertain(OwnershipError::Unavailable(ref detail)))
            if detail == "admitted lease write remains unresolved"
    ));
    assert!(!write.running());
}
