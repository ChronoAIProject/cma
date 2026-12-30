use cma_core_store::undispatched_control::{
    local_publication, persisted_journal_is_empty,
    rules::{journal_empty, no_open, qualifies, PublicationPlan, StopGate},
    stop_gate,
};
use layer2_core::sandbox::{AgentStatus, SandboxStatus, WorkspaceStatus};
use mongodb::bson::{doc, Bson};

#[test]
fn persisted_absence_requires_every_empty_witness() {
    let clean = doc! {"record": {"work": {"receipts": [], "cleanup_debt": []}}};
    assert!(persisted_journal_is_empty(&clean));
    for field in [
        "startup_open_payload",
        "startup_open_provenance",
        "startup_ready_receipt",
        "startup_purge_reservation",
        "startup_failure_receipt",
        "owner_stop_acknowledgement",
    ] {
        let mut row = clean.clone();
        row.insert(field, Bson::Null);
        assert!(!persisted_journal_is_empty(&row), "{field}");
    }
    for row in [
        doc! {},
        doc! {"record": {"work": {"receipts": []}}},
        doc! {"record": {"work": {"receipts": [], "cleanup_debt": {}}}},
        doc! {"record": {"work": {"receipts": [], "cleanup_debt": ["retained"]}}},
        doc! {"record": {"work": {"receipts": ["retained"], "cleanup_debt": []}}},
    ] {
        assert!(!persisted_journal_is_empty(&row), "{row:?}");
    }
}

#[test]
fn typed_journal_and_lifecycle_must_both_prove_absence() {
    assert!(no_open(true, journal_empty(true, true, true, true, true)));
    assert!(!no_open(false, true));
    assert!(!no_open(true, false));
    assert!(!journal_empty(false, true, true, true, true));
    assert!(!journal_empty(true, false, true, true, true));
    assert!(!journal_empty(true, true, false, true, true));
    assert!(!journal_empty(true, true, true, false, true));
    assert!(!journal_empty(true, true, true, true, false));
}

#[test]
fn local_control_requires_matching_durable_lineage_and_placement() {
    let operation = Some("op_lifecycle");
    assert!(qualifies(operation, operation, true, true, true, true));
    assert!(!qualifies(None, None, true, true, true, true));
    assert!(!qualifies(
        operation,
        Some("op_stale"),
        true,
        true,
        true,
        true
    ));
    assert!(!qualifies(operation, operation, false, true, true, true));
    assert!(!qualifies(operation, operation, true, false, true, true));
    assert!(!qualifies(operation, operation, true, true, false, true));
    assert!(!qualifies(operation, operation, true, true, true, false));
}

#[test]
fn workspace_stop_checks_local_proof_only_while_preparing() {
    assert_eq!(
        stop_gate(WorkspaceStatus::Preparing, true),
        StopGate::RequireUndispatched
    );
    assert_eq!(
        stop_gate(WorkspaceStatus::Preparing, false),
        StopGate::Denied
    );
    for local in [false, true] {
        assert_eq!(stop_gate(WorkspaceStatus::Ready, local), StopGate::Allowed);
        assert_eq!(
            stop_gate(WorkspaceStatus::Removing, local),
            StopGate::Allowed
        );
        assert_eq!(stop_gate(WorkspaceStatus::Failed, local), StopGate::Denied);
        assert_eq!(stop_gate(WorkspaceStatus::Removed, local), StopGate::Denied);
    }
}

#[test]
fn offline_delete_takes_precedence_over_undispatched_delete() {
    use AgentStatus::{Deleting, Starting, Stopping};
    use PublicationPlan::{Delegate, OfflineDelete, Stop, UndispatchedDelete};
    use SandboxStatus::{Active, Paused};

    assert_eq!(
        local_publication(Deleting, Paused, true, true),
        OfflineDelete
    );
    assert_eq!(
        local_publication(Deleting, Paused, true, false),
        OfflineDelete
    );
    assert_eq!(
        local_publication(Deleting, Paused, false, true),
        UndispatchedDelete
    );
    assert_eq!(local_publication(Deleting, Active, true, false), Delegate);
    assert_eq!(local_publication(Stopping, Active, false, true), Stop);
    assert_eq!(local_publication(Stopping, Paused, true, false), Delegate);
    assert_eq!(local_publication(Starting, Paused, true, true), Delegate);
}
