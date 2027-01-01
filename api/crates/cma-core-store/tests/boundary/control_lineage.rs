//! Settled Delete evidence and control lineage, with real rows, leases and replies.
use cma_core_store::agent_control_lineage::{
    check_parents, check_target, empty_effect_journal, has_settled_agent_delete, no_open_record,
    runs_stop, settled_startup_authority, EFFECT_WITNESSES,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentControlStoreError, AgentControlTarget},
    Agent, AgentOrigin, AgentStatus, Workspace, Worktree,
};
use mongodb::bson::{doc, serialize_to_document, Bson, Document};

const NOW: &str = "2026-09-05T00:30:01Z";

pub(super) fn lease(kind: MajorOpKind) -> ActiveOpLease {
    let mut lease =
        ActiveOpLease::successor(None, "delete-one".into(), kind, "worker".into(), 1_000).unwrap();
    lease.op_fence = 9;
    lease
}

/// A deleted Agent and its row with an offline proof.
fn deleted() -> (Agent, Document) {
    let mut agent = super::retained_decisions::agent();
    agent.status = AgentStatus::Deleted;
    agent.deleted_at = Some(NOW.into());
    let row = doc! {
        "_id": agent.id.as_str(),
        "owner": agent.owner.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
        "workspace_id": agent.workspace_id.as_str(),
        "worktree_id": agent.worktree_id.as_str(),
        "revision": 5_i64,
        "op_lease": serialize_to_document(&lease(MajorOpKind::DeleteAgent)).unwrap(),
        "agent_settled_operation": {
            "operation_id": "delete-one", "op_fence": 9_i64, "observation_generation": 5_i64,
        },
        "agent_delete_finality": {"kind": "offline", "sandbox_fence": 3_i64},
        "record": {"work": {"receipts": [], "cleanup_debt": []}},
    };
    (agent, row)
}

/// The same Agent without any runtime effect.
fn never_opened() -> (Agent, Document) {
    let (mut agent, mut row) = deleted();
    agent.origin = AgentOrigin::Lifecycle {
        operation_id: "create".into(),
    };
    agent.conversation.runtime_generation = None;
    agent.ready_at = None;
    row.insert("agent_delete_finality", doc! {"kind": "undispatched"});
    (agent, row)
}

#[test]
fn a_settled_delete_needs_every_column_of_its_agent() {
    let (agent, row) = deleted();
    assert!(has_settled_agent_delete(&row, &agent));
    for column in ["_id", "owner", "sandbox_id", "workspace_id", "worktree_id"] {
        for changed in [Bson::String("other".into()), Bson::Null, Bson::Int64(1)] {
            let mut other = row.clone();
            other.insert(column, changed);
            assert!(!has_settled_agent_delete(&other, &agent), "{column}");
        }
    }
    let mut running = agent.clone();
    running.status = AgentStatus::Deleting;
    assert!(!has_settled_agent_delete(&row, &running));
    for time in [None, Some("yesterday".to_owned())] {
        let mut undated = agent.clone();
        undated.deleted_at = time;
        assert!(!has_settled_agent_delete(&row, &undated));
    }
}

#[test]
fn a_settled_delete_needs_its_exact_operation() {
    let (agent, row) = deleted();
    let with_lease = |change: fn(&mut ActiveOpLease)| {
        let mut changed = lease(MajorOpKind::DeleteAgent);
        change(&mut changed);
        let mut other = row.clone();
        other.insert("op_lease", serialize_to_document(&changed).unwrap());
        has_settled_agent_delete(&other, &agent)
    };
    assert!(with_lease(|_| {}));
    let changes: [fn(&mut ActiveOpLease); 5] = [
        |lease| lease.op_kind = MajorOpKind::StopAgent,
        |lease| lease.phase = OpExecPhase::FencingRollback,
        |lease| lease.op_id.clear(),
        |lease| lease.op_id = "delete-two".into(),
        |lease| lease.op_fence = 10,
    ];
    for change in changes {
        assert!(!with_lease(change));
    }
    for (field, value) in [
        ("operation_id", Bson::String("delete-two".into())),
        ("op_fence", Bson::Int64(8)),
        ("op_fence", Bson::Int32(9)),
        ("observation_generation", Bson::Int64(4)),
    ] {
        let mut other = row.clone();
        let settled = other.get_document_mut("agent_settled_operation").unwrap();
        settled.insert(field, value);
        assert!(!has_settled_agent_delete(&other, &agent), "{field}");
    }
    let mut later = row.clone();
    later.insert("revision", 6_i64);
    assert!(!has_settled_agent_delete(&later, &agent));
    for field in [
        "op_lease",
        "agent_settled_operation",
        "agent_delete_finality",
    ] {
        let mut other = row.clone();
        other.remove(field);
        assert!(!has_settled_agent_delete(&other, &agent), "{field}");
    }
}

#[test]
fn an_undispatched_delete_needs_an_agent_that_never_opened() {
    let (agent, row) = never_opened();
    assert!(no_open_record(&row, &agent));
    assert!(has_settled_agent_delete(&row, &agent));
    let mut manual = agent.clone();
    manual.origin = AgentOrigin::Manual;
    assert!(!no_open_record(&row, &manual));
    assert!(!has_settled_agent_delete(&row, &manual));
    let mut refused = row.clone();
    refused.insert(
        "agent_delete_finality",
        doc! {"kind": "undispatched", "more": 1},
    );
    assert!(!has_settled_agent_delete(&refused, &agent));
}

/// Each case keeps one half of the proof whole and breaks the other half.
#[test]
fn one_half_of_a_settled_delete_proves_nothing() {
    let (agent, row) = deleted();
    let (unopened, undispatched) = never_opened();
    assert!(has_settled_agent_delete(&row, &agent));
    assert!(has_settled_agent_delete(&undispatched, &unopened));

    // The operation is settled and its finality is refused.
    for refused in [
        doc! {"kind": "offline"},
        doc! {"kind": "offline", "sandbox_fence": 3_i32},
        doc! {"kind": "other", "sandbox_fence": 3_i64},
        doc! {"kind": "undispatched"},
        doc! {},
    ] {
        let mut other = row.clone();
        other.insert("agent_delete_finality", refused.clone());
        assert!(!has_settled_agent_delete(&other, &agent), "{refused}");
    }

    // The finality is proved and the operation is another one.
    for (agent, row) in [(&agent, &row), (&unopened, &undispatched)] {
        for (path, value) in [("op_fence", 8_i64), ("observation_generation", 6)] {
            let mut other = row.clone();
            let settled = other.get_document_mut("agent_settled_operation").unwrap();
            settled.insert(path, value);
            assert!(!has_settled_agent_delete(&other, agent), "{path}");
        }
    }

    // Both are proved, but the Agent of the row is not deleted yet.
    let mut deleting = agent.clone();
    deleting.status = AgentStatus::Deleting;
    assert!(!has_settled_agent_delete(&row, &deleting));

    // An Agent that names no effect keeps one in its journal, and an empty journal belongs to an Agent that names one.
    let mut witnessed = undispatched.clone();
    witnessed.insert("startup_open_payload", Bson::Null);
    assert!(unopened.has_no_runtime_effects());
    assert!(!no_open_record(&witnessed, &unopened));
    assert!(!has_settled_agent_delete(&witnessed, &unopened));
    let mut opened = unopened.clone();
    opened.conversation.runtime_generation = Some(1);
    assert!(!opened.has_no_runtime_effects());
    assert!(empty_effect_journal(&undispatched, &opened));
    assert!(!no_open_record(&undispatched, &opened));
    assert!(!has_settled_agent_delete(&undispatched, &opened));
}

#[test]
fn an_effect_journal_is_empty_only_without_any_evidence() {
    let (agent, row) = never_opened();
    assert!(empty_effect_journal(&row, &agent));
    // The names are written out, so a lost or renamed witness fails here.
    let witnesses = [
        "startup_open_payload",
        "startup_open_provenance",
        "startup_ready_receipt",
        "startup_purge_reservation",
        "startup_failure_receipt",
        "owner_stop_acknowledgement",
    ];
    assert_eq!(EFFECT_WITNESSES, witnesses);
    for field in witnesses {
        let mut other = row.clone();
        other.insert(field, Bson::Null);
        assert!(!empty_effect_journal(&other, &agent), "{field}");
    }
    for work in [
        doc! {"receipts": []},
        doc! {"cleanup_debt": []},
        doc! {"receipts": [1], "cleanup_debt": []},
        doc! {"receipts": [], "cleanup_debt": [1]},
        doc! {"receipts": Bson::Null, "cleanup_debt": []},
    ] {
        let mut other = row.clone();
        other.insert("record", doc! {"work": work});
        assert!(!empty_effect_journal(&other, &agent));
    }
    let mut waiting = agent.clone();
    waiting.work.cleanup_not_before = Some(NOW.into());
    assert!(!empty_effect_journal(&row, &waiting));
    let mut restarted = agent;
    restarted.work.pre_restart_command_order = Some(0);
    assert!(!empty_effect_journal(&row, &restarted));
}

#[test]
fn a_purge_reply_proves_only_its_own_agent() {
    let (agent, mut row) = deleted();
    let key = |agent: &str, action: &str| {
        let keys = lease(MajorOpKind::DeleteAgent).effect_keys(agent);
        keys.supervisor_operation_key(action).as_str().to_owned()
    };
    let exact = key("agt_fixture", "purge_agent_slot");
    let mut proves = |fence: i64, slot: &str, operation: &str| {
        row.insert(
            "agent_delete_finality",
            doc! {
                "authority_fence": fence,
                "receipt": {"rt_op_id": operation, "slot": slot},
            },
        );
        has_settled_agent_delete(&row, &agent)
    };
    assert!(proves(9, "agt_fixture", &exact));
    assert!(!proves(8, "agt_fixture", &exact));
    assert!(!proves(9, "agt_other", &exact));
    assert!(!proves(
        9,
        "agt_fixture",
        &key("agt_other", "purge_agent_slot")
    ));
    assert!(!proves(9, "agt_fixture", &key("agt_fixture", "stop_agent")));
}

#[test]
fn a_failed_startup_hands_on_only_its_settled_fence() {
    let row = |reservation: Document, settled: Document| {
        doc! {
            "agent_settled_operation": settled,
            "startup_failure_receipt": {"reservation": reservation},
        }
    };
    let reserved = doc! {
        "operation_id": "startup", "write_fence": 7_i64, "authority_fence": 8_i64,
    };
    let settled = doc! {"operation_id": "startup", "op_fence": 7_i64};
    let authority = |row: &Document, fence| settled_startup_authority(row, fence);
    let exact = row(reserved.clone(), settled.clone());
    assert_eq!(authority(&exact, 7).unwrap(), Some(8));
    assert_eq!(authority(&exact, 6).unwrap(), None);
    assert_eq!(authority(&doc! {}, u64::MAX).unwrap(), None);
    assert!(matches!(
        authority(&exact, u64::MAX),
        Err(AgentControlStoreError::Corrupt(detail)) if detail.contains("settled startup fence")
    ));
    for changed in [
        doc! {"operation_id": "restart", "op_fence": 7_i64},
        doc! {"operation_id": "startup", "op_fence": 6_i64},
    ] {
        let other = row(reserved.clone(), changed);
        assert!(matches!(
            authority(&other, 7),
            Err(AgentControlStoreError::Conflict)
        ));
    }
    for fence in [Bson::Int64(-1), Bson::Int32(8), Bson::Null] {
        let mut changed = reserved.clone();
        changed.insert("authority_fence", fence);
        assert!(matches!(
            authority(&row(changed, settled.clone()), 7),
            Err(AgentControlStoreError::Conflict)
        ));
    }
}

#[test]
fn a_control_is_refused_for_its_first_difference() {
    let agent = super::retained_decisions::agent();
    let target = AgentControlTarget::from(&agent);
    assert!(check_target(&agent, &target).is_ok());
    let mut lineage = target.clone();
    lineage.workspace_id.0 = "wks_other".into();
    assert!(matches!(
        check_target(&agent, &lineage),
        Err(AgentControlStoreError::Conflict)
    ));
    let mut unset = agent.clone();
    unset.work.next_fence = 0;
    assert!(matches!(
        check_target(&unset, &lineage),
        Err(AgentControlStoreError::Corrupt(detail)) if detail == "agent revision or work fence is invalid"
    ));
    let mut owner = lineage;
    owner.owner.0 = "other".into();
    assert!(matches!(
        check_target(&unset, &owner),
        Err(AgentControlStoreError::NotFound)
    ));
    let mut identity = owner;
    identity.agent_id.0 = "agt_other".into();
    assert!(matches!(
        check_target(&unset, &identity),
        Err(AgentControlStoreError::Corrupt(detail)) if detail == "agent storage identity does not match its key"
    ));
}

pub(super) fn parents() -> (Worktree, Workspace) {
    let worktree = serde_json::from_value(serde_json::json!({
        "id": "wkt_fixture", "workspace_id": "wks_fixture", "sandbox_id": "sbx_lifecycle",
        "owner": "owner", "name": "wt-1", "path": "/home/cma/workspace-test/.worktrees/wt-1",
        "branch": "cma/wt-1", "base_commit": "base-14", "status": "creating",
        "agent_id": "agt_fixture", "revision": 1
    }))
    .unwrap();
    let workspace = serde_json::from_value(serde_json::json!({
        "id": "wks_fixture", "sandbox_id": "sbx_lifecycle", "owner": "owner",
        "origin": {"type": "manual"},
        "profile": {"id": "wsp_fixture", "revision": 1, "digest": "profile", "content": {
            "location": {"type": "directory", "name": "workspace-test"}, "name": "workspace-test"
        }},
        "name": "workspace-test", "path": "/home/cma/workspace-test", "source": {"type": "empty"},
        "resolved_commit": "base-14", "status": "ready",
        "work": {"ready_at": "2026-09-05T00:00:00Z", "next_fence": 1, "attempts": 0},
        "next_worktree_number": 2, "created_at": "2026-09-05T00:00:00Z", "revision": 1
    }))
    .unwrap();
    (worktree, workspace)
}

#[test]
fn every_parent_belongs_to_the_agent() {
    let agent = super::retained_decisions::agent();
    let sandbox = super::retained_decisions::sandbox();
    let (worktree, workspace) = parents();
    assert!(check_parents(&agent, &worktree, &workspace, &sandbox).is_ok());
    let trees: [fn(&mut Worktree); 6] = [
        |tree| tree.id.0 = "wkt_other".into(),
        |tree| tree.agent_id = None,
        |tree| tree.agent_id.as_mut().unwrap().0 = "agt_other".into(),
        |tree| tree.workspace_id.0 = "wks_other".into(),
        |tree| tree.sandbox_id.0 = "sbx_other".into(),
        |tree| tree.owner.0 = "other".into(),
    ];
    for change in trees {
        let mut other = worktree.clone();
        change(&mut other);
        assert!(check_parents(&agent, &other, &workspace, &sandbox).is_err());
    }
    let spaces: [fn(&mut Workspace); 3] = [
        |space| space.id.0 = "wks_other".into(),
        |space| space.sandbox_id.0 = "sbx_other".into(),
        |space| space.owner.0 = "other".into(),
    ];
    for change in spaces {
        let mut other = workspace.clone();
        change(&mut other);
        assert!(check_parents(&agent, &worktree, &other, &sandbox).is_err());
    }
    let mut foreign = sandbox.clone();
    foreign.owner.0 = "other".into();
    assert!(check_parents(&agent, &worktree, &workspace, &foreign).is_err());
    let mut moved = sandbox;
    moved.id.0 = "sbx_other".into();
    assert!(check_parents(&agent, &worktree, &workspace, &moved).is_err());
}

#[test]
fn an_agent_runs_only_its_own_stop() {
    let mut agent = super::retained_decisions::agent();
    assert!(!runs_stop(&agent, "delete-one"));
    agent.hydrate_operation_lease(Some(lease(MajorOpKind::StopAgent)));
    assert!(runs_stop(&agent, "delete-one"));
    assert!(!runs_stop(&agent, "delete-two"));
    agent.hydrate_operation_lease(Some(lease(MajorOpKind::DeleteAgent)));
    assert!(!runs_stop(&agent, "delete-one"));
}
