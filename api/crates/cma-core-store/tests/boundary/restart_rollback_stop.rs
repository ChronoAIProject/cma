use cma_core_store::restart_rollback_stop::rules::*;

#[test]
fn only_restart_delete_carries_the_exact_stop_time() {
    assert!(closure_needed(true, true));
    assert!(!closure_needed(false, true));
    assert!(!closure_needed(true, false));
    assert!(closure_matches(
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:00Z"
    ));
    assert!(!closure_matches(
        "2026-01-01T00:00:00Z",
        "2026-01-01T00:00:01Z"
    ));
}

#[test]
fn stop_receipt_requires_exact_agent_lineage_and_no_processes() {
    let agent = AgentEvidence {
        stopped: true,
        owner_stop: true,
        pending_stop: false,
        active_lease: false,
        stopped_at: Some("time"),
        conversation: Some("conversation"),
        workspace: "workspace",
        sandbox: "sandbox",
        slot: "slot",
    };
    let witness = StopWitness {
        completed_at: "time",
        time_valid: true,
        conversation: "conversation",
        conversation_nonblank: true,
        workspace: Some("workspace"),
        sandbox: "sandbox",
        slot: "slot",
        runtime_generation: 1,
        boot: "boot",
        home: "home",
        processes: 0,
    };
    assert!(valid_agent_witness(agent, witness));
    assert!(!valid_agent_witness(
        AgentEvidence {
            active_lease: true,
            ..agent
        },
        witness
    ));
    for wrong in [
        StopWitness {
            processes: 1,
            ..witness
        },
        StopWitness {
            runtime_generation: 0,
            ..witness
        },
        StopWitness {
            workspace: Some("foreign"),
            ..witness
        },
        StopWitness {
            slot: "foreign",
            ..witness
        },
        StopWitness {
            completed_at: "wrong",
            ..witness
        },
    ] {
        assert!(!valid_agent_witness(agent, wrong));
    }
}

#[test]
fn rollback_authority_is_the_exact_successor_of_the_written_fence() {
    let lease = LeaseEvidence {
        restart: true,
        rollback: true,
        operation: "op",
        current_fence: 4,
        fence: 4,
        originating_fence: 2,
        action: "action",
        revision: 10,
    };
    let witness = RollbackEvidence {
        reserved_operation: "op",
        reserved_origin: 2,
        write_fence: 3,
        reserved_authority: 4,
        reserved_action: "action",
        settled_operation: "op",
        settled_fence: 4,
        settled_revision: 9,
        response_authority: 4,
        response_action: "action",
        provenance_origin: 2,
    };
    assert!(valid_rollback_fence(lease, witness));
    assert!(!valid_rollback_fence(
        LeaseEvidence {
            current_fence: 5,
            ..lease
        },
        witness
    ));
    for wrong in [
        RollbackEvidence {
            response_authority: 3,
            ..witness
        },
        RollbackEvidence {
            write_fence: u64::MAX,
            ..witness
        },
        RollbackEvidence {
            settled_revision: 11,
            ..witness
        },
        RollbackEvidence {
            provenance_origin: 3,
            ..witness
        },
        RollbackEvidence {
            settled_operation: "foreign",
            ..witness
        },
    ] {
        assert!(!valid_rollback_fence(lease, wrong));
    }
}
