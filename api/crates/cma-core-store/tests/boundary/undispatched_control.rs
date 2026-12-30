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

#[test]
fn paused_sandbox_requires_a_positive_signed_fence() {
    use cma_core_store::undispatched_control::offline_sandbox_fence;

    for (bson, expected) in [
        (Bson::Int32(1), Some(1)),
        (Bson::Int64(i64::MAX), Some(i64::MAX as u64)),
        (Bson::Int32(0), None),
        (Bson::Int64(-1), None),
        (Bson::Double(1.0), None),
        (Bson::String("1".into()), None),
    ] {
        assert_eq!(
            offline_sandbox_fence(&doc! {"op_lease":{"op_fence":bson}}),
            expected
        );
    }
    assert_eq!(offline_sandbox_fence(&doc! {}), None);
    assert_eq!(offline_sandbox_fence(&doc! {"op_lease":{}}), None);
}

#[test]
fn ready_receipt_precedes_only_a_matching_pinned_open() {
    use cma_core_store::undispatched_control::{offline_materialization_key, rules::OfflineTarget};
    let target = OfflineTarget {
        agent: "agt_local",
        path: "/work/one",
        workspace: "ws",
        worktree: "one",
    };
    let mut row = doc! {
        "startup_ready_receipt":{"proof":{"agent_id":"agt_local","worktree_path":"/work/one","effect_key":"ready"}},
        "startup_open_payload":{"resources":{"agent_id":"agt_local","worktree":{"workspace":"ws","name":"one"}},"rt_op_id":"pinned"},
    };
    assert_eq!(offline_materialization_key(&row, target), Some("ready"));
    row.insert(
        "startup_ready_receipt",
        doc! {"proof":{"agent_id":"agt_other","worktree_path":"/work/one","effect_key":"wrong"}},
    );
    assert_eq!(offline_materialization_key(&row, target), Some("pinned"));
    row.insert(
        "startup_ready_receipt",
        doc! {"proof":{"agent_id":"agt_local","worktree_path":"/other","effect_key":"wrong"}},
    );
    assert_eq!(offline_materialization_key(&row, target), Some("pinned"));
    row.insert(
        "startup_ready_receipt",
        doc! {"proof":{"agent_id":"agt_local","worktree_path":"/work/one","effect_key":null}},
    );
    assert_eq!(offline_materialization_key(&row, target), Some("pinned"));
    for (agent, workspace, name) in [
        ("agt_other", "ws", "one"),
        ("agt_local", "elsewhere", "one"),
        ("agt_local", "ws", "other"),
    ] {
        row.insert("startup_open_payload", doc! {"resources":{"agent_id":agent,"worktree":{"workspace":workspace,"name":name}},"rt_op_id":"wrong"});
        assert_eq!(offline_materialization_key(&row, target), None);
    }
}

#[test]
fn manual_start_needs_workspace_control_for_offline_delete() {
    use cma_core_store::undispatched_control::rules::permits_offline_delete;
    assert!(permits_offline_delete(Some("ready"), false, false, false));
    assert!(permits_offline_delete(None, true, false, false));
    assert!(permits_offline_delete(None, false, true, true));
    assert!(!permits_offline_delete(None, false, false, true));
    assert!(!permits_offline_delete(None, false, true, false));
    assert!(!permits_offline_delete(None, false, false, false));
}

#[test]
fn staged_stop_rechecks_the_exact_claim_and_revision() {
    use cma_core_store::undispatched_control::rules::stage_stop_matches;
    assert!(stage_stop_matches(true, true, 9, 9, true, true, true));
    assert!(!stage_stop_matches(false, true, 9, 9, true, true, true));
    assert!(!stage_stop_matches(true, false, 9, 9, true, true, true));
    assert!(!stage_stop_matches(true, true, 10, 9, true, true, true));
    assert!(!stage_stop_matches(true, true, 9, 9, false, true, true));
    assert!(!stage_stop_matches(true, true, 9, 9, true, false, true));
    assert!(!stage_stop_matches(true, true, 9, 9, true, true, false));
}
