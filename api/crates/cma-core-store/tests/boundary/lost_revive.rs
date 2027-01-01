use super::retained_decisions::sandbox;
use cma_core_store::sandbox_transactions::lost_revive::{
    can_recover_lost_revive, LifecycleCommandReceipt,
};
use cma_core_store::sandbox_transactions::lost_revive_rules::{
    command_receipt_named, lost_revive_child, lost_revive_recoverable, previous_admission_fence,
    revive_rollback_dispatch, LostReviveChild, LostReviveLease,
};
use cma_sandbox_domain::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, SandboxStatus};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Document};
use mongodb::error::Error;

#[test]
fn only_a_parked_rollback_of_a_lost_runtime_recovers() {
    for phase in [OpExecPhase::Executing, OpExecPhase::FencingRollback] {
        for bits in 0..16_u8 {
            let [paused, runtime, in_flight, runtime_lost] =
                [1, 2, 4, 8].map(|bit| bits & bit != 0);
            let lease = LostReviveLease {
                phase,
                runtime_lost,
            };
            assert_eq!(
                lost_revive_recoverable(paused, runtime, in_flight, Some(lease)),
                phase == OpExecPhase::FencingRollback
                    && paused
                    && !runtime
                    && !in_flight
                    && runtime_lost
            );
            assert!(!lost_revive_recoverable(paused, runtime, in_flight, None));
        }
    }
    let mut parked = sandbox();
    parked.status = SandboxStatus::Paused;
    parked.runtime = None;
    assert!(!can_recover_lost_revive(&parked));
}

#[test]
fn only_the_current_dispatch_rolls_back() {
    for bits in 0..16_u8 {
        let [reviving, runtime, current, runtime_lost] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let status = if reviving {
            SandboxStatus::Reviving
        } else {
            SandboxStatus::Active
        };
        let due = |in_flight| {
            revive_rollback_dispatch(status, runtime, in_flight, 4, |l, r| l == r, runtime_lost)
        };
        assert_eq!(due(Some(if current { 4 } else { 5 })), bits == 0b1101);
        assert!(!due(None));
    }
}

#[test]
fn a_child_of_this_revive_is_not_written_again() {
    let child = |parked| lost_revive_child(parked, 4, |l, r| l == r);
    assert_eq!(child(None), LostReviveChild::Install);
    assert_eq!(child(Some(4)), LostReviveChild::Keep);
    assert_eq!(child(Some(3)), LostReviveChild::Replace(3));
    assert_eq!(previous_admission_fence(0), None);
    assert_eq!(previous_admission_fence(4), Some(4));
}

#[test]
fn a_receipt_needs_its_exact_digest() {
    assert!(command_receipt_named(Some("d1"), "d1"));
    assert!(!command_receipt_named(Some("d10"), "d1"));
    assert!(!command_receipt_named(Some(""), "d1"));
    assert!(!command_receipt_named(None, "d1"));
}

#[test]
fn an_unknown_commit_is_confirmed_only_by_its_own_event() {
    let event = |seq| SandboxEvent {
        sandbox_id: SandboxId("sbx_fixture".into()),
        seq,
        appended_at: "2026-09-05T00:01:00Z".into(),
        kind: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        },
    };
    let receipt = LifecycleCommandReceipt {
        event: event(4),
        digest: "digest".into(),
    };
    let row = |event: &SandboxEvent, digest: &str| -> Document {
        let mut row =
            cma_core_store::sandbox_storage::event_records::event_document(event).unwrap();
        row.insert("lifecycle_command_receipt", digest);
        row
    };
    let unknown = || Error::custom("no reply");

    assert!(receipt
        .confirm(Some(row(&receipt.event, "digest")), unknown())
        .is_ok());
    for absent in [None, Some(row(&receipt.event, "other")), Some(doc! {})] {
        assert!(matches!(
            receipt.confirm(absent, unknown()),
            Err(SandboxStoreError::Unavailable(_))
        ));
    }
    assert!(matches!(
        receipt.confirm(Some(row(&event(5), "digest")), unknown()),
        Err(SandboxStoreError::Corrupt(message))
            if message == "Sandbox lifecycle receipt disagrees with its event"
    ));
}

#[test]
fn the_readback_names_the_event_and_its_receipt() {
    use cma_core_store::sandbox_transactions::lost_revive::recorded_event_filter;

    let event = SandboxEvent {
        sandbox_id: SandboxId("sbx_fixture".into()),
        seq: 4,
        appended_at: "2026-09-05T00:01:00Z".into(),
        kind: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Paused,
            to: SandboxStatus::Reviving,
        },
    };
    let stored = cma_core_store::sandbox_storage::event_records::event_document(&event).unwrap();
    let receipt = LifecycleCommandReceipt {
        event,
        digest: "digest".into(),
    };
    assert_eq!(
        recorded_event_filter(&receipt),
        doc! {"_id": stored.get_str("_id").unwrap(), "lifecycle_command_receipt": "digest"}
    );
}
