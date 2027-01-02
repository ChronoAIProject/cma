use cma_operation_runner::claim::{
    workspace_claim, workspace_probe, Action, ClaimCustody, Probe, ProbeCustody, WorkspaceClaim,
    WorkspaceProbe,
};

const FIRST_MEMORY_PROBE: WorkspaceProbe = WorkspaceProbe {
    operation_present: false,
    preparing: true,
    resolved_commit_present: false,
    prepare_recovery_present: false,
    attempts: 0,
    custody: ProbeCustody::Memory {
        work_lease_present: false,
        next_work_fence: 1,
    },
};

const FIRST_MONGO_PROBE: WorkspaceProbe = WorkspaceProbe {
    custody: ProbeCustody::Mongo {
        staged_work_fence: 1,
        binding_matches: None,
    },
    ..FIRST_MEMORY_PROBE
};

#[test]
fn probe_checks_first_preparation_and_binding_before_decode() {
    assert_eq!(workspace_probe(FIRST_MEMORY_PROBE), Probe::Start);
    assert_eq!(workspace_probe(FIRST_MONGO_PROBE), Probe::Start);

    for first in [FIRST_MEMORY_PROBE, FIRST_MONGO_PROBE] {
        for input in [
            WorkspaceProbe {
                preparing: false,
                ..first
            },
            WorkspaceProbe {
                resolved_commit_present: true,
                ..first
            },
            WorkspaceProbe {
                prepare_recovery_present: true,
                ..first
            },
            WorkspaceProbe {
                attempts: 1,
                ..first
            },
        ] {
            assert_eq!(workspace_probe(input), Probe::Decline, "{input:?}");
        }
        // Raw present includes BSON null. The unbound Mongo path lets the
        // original decoder surface a corrupt operation value.
        assert_eq!(
            workspace_probe(WorkspaceProbe {
                operation_present: true,
                attempts: 7,
                ..first
            }),
            Probe::Decode
        );
    }

    for custody in [
        ProbeCustody::Memory {
            work_lease_present: true,
            next_work_fence: 1,
        },
        ProbeCustody::Memory {
            work_lease_present: false,
            next_work_fence: 2,
        },
        ProbeCustody::Mongo {
            staged_work_fence: 2,
            binding_matches: None,
        },
        ProbeCustody::Mongo {
            staged_work_fence: 1,
            binding_matches: Some(true),
        },
        ProbeCustody::Mongo {
            staged_work_fence: 1,
            binding_matches: Some(false),
        },
    ] {
        let input = WorkspaceProbe {
            custody,
            ..FIRST_MEMORY_PROBE
        };
        assert_eq!(workspace_probe(input), Probe::Decline, "{input:?}");
    }

    for (binding_matches, expected) in [
        (None, Probe::Decode),
        (Some(true), Probe::Decode),
        (Some(false), Probe::Decline),
    ] {
        assert_eq!(
            workspace_probe(WorkspaceProbe {
                operation_present: true,
                custody: ProbeCustody::Mongo {
                    staged_work_fence: 12,
                    binding_matches,
                },
                ..FIRST_MONGO_PROBE
            }),
            expected
        );
    }
}

const CLAIM: WorkspaceClaim<'static> = WorkspaceClaim {
    expected_kind: true,
    incumbent_holder: "workspace-admission",
    requesting_holder: "replica-b",
    lease_until_ms: 7000,
    now_ms: 7000,
    custody: ClaimCustody::MongoUnbound {
        executing: true,
        admitted_fence_present: false,
        deadline_at_ms: 187000,
        budget_ms: 180000,
    },
};

#[test]
fn claim_checks_store_policy_and_canonical_admission() {
    assert_eq!(workspace_claim(CLAIM), Action::Transfer);

    for (custody, requesting_holder, now_ms, expected) in [
        (
            ClaimCustody::Memory,
            "workspace-admission",
            6999,
            Action::Resume,
        ),
        (ClaimCustody::Memory, "replica-b", 6999, Action::Decline),
        (
            ClaimCustody::Memory,
            "workspace-admission",
            7000,
            Action::Reacquire,
        ),
        (ClaimCustody::Memory, "replica-b", 7001, Action::Transfer),
        (
            ClaimCustody::MongoBound,
            "workspace-admission",
            6999,
            Action::Decline,
        ),
        (ClaimCustody::MongoBound, "replica-b", 6999, Action::Decline),
        (
            ClaimCustody::MongoBound,
            "workspace-admission",
            7000,
            Action::Reacquire,
        ),
        (
            ClaimCustody::MongoBound,
            "replica-b",
            7000,
            Action::Transfer,
        ),
        (CLAIM.custody, "workspace-admission", 6999, Action::Decline),
        (
            CLAIM.custody,
            "workspace-admission",
            7000,
            Action::Reacquire,
        ),
        (CLAIM.custody, "replica-b", 7001, Action::Transfer),
    ] {
        let input = WorkspaceClaim {
            custody,
            requesting_holder,
            now_ms,
            ..CLAIM
        };
        assert_eq!(workspace_claim(input), expected, "{input:?}");
        assert_eq!(
            workspace_claim(WorkspaceClaim {
                expected_kind: false,
                ..input
            }),
            Action::Decline
        );
    }

    for input in [
        WorkspaceClaim {
            incumbent_holder: "workspace-admission ",
            ..CLAIM
        },
        WorkspaceClaim {
            custody: ClaimCustody::MongoUnbound {
                executing: false,
                admitted_fence_present: false,
                deadline_at_ms: 187000,
                budget_ms: 180000,
            },
            ..CLAIM
        },
        WorkspaceClaim {
            custody: ClaimCustody::MongoUnbound {
                executing: true,
                admitted_fence_present: true,
                deadline_at_ms: 187000,
                budget_ms: 180000,
            },
            ..CLAIM
        },
        WorkspaceClaim {
            custody: ClaimCustody::MongoUnbound {
                executing: true,
                admitted_fence_present: false,
                deadline_at_ms: 186999,
                budget_ms: 180000,
            },
            ..CLAIM
        },
        WorkspaceClaim {
            custody: ClaimCustody::MongoUnbound {
                executing: true,
                admitted_fence_present: false,
                deadline_at_ms: 187001,
                budget_ms: 180000,
            },
            ..CLAIM
        },
    ] {
        assert_eq!(workspace_claim(input), Action::Decline, "{input:?}");
    }
}

#[test]
fn claim_refuses_unrepresentable_unbound_budget_differences() {
    let custody = ClaimCustody::MongoUnbound {
        executing: true,
        admitted_fence_present: false,
        deadline_at_ms: i64::MAX,
        budget_ms: 180000,
    };
    assert_eq!(
        workspace_claim(WorkspaceClaim {
            lease_until_ms: i64::MAX - 180000,
            now_ms: i64::MAX,
            custody,
            ..CLAIM
        }),
        Action::Transfer
    );
    // Wrapping subtraction would make this positive difference 180000.
    assert_eq!(
        workspace_claim(WorkspaceClaim {
            lease_until_ms: i64::MAX - 179999,
            now_ms: i64::MAX,
            custody: ClaimCustody::MongoUnbound {
                executing: true,
                admitted_fence_present: false,
                deadline_at_ms: i64::MIN,
                budget_ms: 180000,
            },
            ..CLAIM
        }),
        Action::Decline
    );
    assert_eq!(
        workspace_claim(WorkspaceClaim {
            lease_until_ms: i64::MIN,
            custody,
            ..CLAIM
        }),
        Action::Decline
    );
}

mod outcome_cases;
mod receiver_cases;
mod fenced_timeout;

mod ownership;

mod receiver_maintenance;
mod removal_receipt;
mod workspace_displacement;
mod workspace_native_pin;
mod workspace_parent;
mod routing_cases;
#[path = "boundary/writer.rs"]
mod writer;

#[path = "boundary/agent_create_end.rs"]
mod agent_create_end;

#[path = "ownership/workspace_attempt.rs"]
mod workspace_attempt;
#[path = "boundary/receiver_claim_rules.rs"]
mod receiver_claim_rules;
#[path = "boundary/receiver_custody_rules.rs"]
mod receiver_custody_rules;
#[path = "boundary/receiver_renewal.rs"]
mod receiver_renewal;

#[path = "boundary/delete_agent.rs"]
mod delete_agent;

mod start_agent_rules;

mod remove_workspace_boundary;

mod startup_rollback_rules;

mod create_workspace;
mod create_workspace_prepared;
mod create_workspace_runtime;
mod create_workspace_publication;
mod create_workspace_guarded_publication;
mod create_workspace_setup;
mod create_workspace_readiness;

mod create_workspace_claim_transaction;
mod create_workspace_provenance;
mod create_workspace_parent_read;
mod create_workspace_memory_custody;

#[path = "boundary/agent_cleanup_retry.rs"]
mod agent_cleanup_retry;

#[path = "boundary/provider_handover.rs"]
mod provider_handover;
#[path = "boundary/create_credential_dispatch.rs"]
mod create_credential_dispatch;

#[path = "boundary/delete_settlement_rules.rs"]
mod delete_settlement_rules;

mod workspace_removal_terminal;
mod create_workspace_terminal_frame;
mod create_workspace_write_frame;
mod workspace_memory_renewal;

mod create_workspace_memory_target;
mod create_workspace_process;
mod create_workspace_prepared_admission;
mod create_workspace_target_continuation;
mod create_workspace_claim_creation;
mod create_workspace_claim_entry;
mod create_workspace_memory_terminal;
mod create_workspace_memory_creation;

#[path = "boundary/restart_store.rs"]
mod restart_store;

#[path = "boundary/provision_reserved_home_release.rs"]
mod provision_reserved_home_release;

#[path = "boundary/turn_publication.rs"]
mod turn_publication;

#[path = "boundary/pause_effect_receipts.rs"]
mod pause_effect_receipts;

mod create_workspace_memory_lifecycle;

mod create_workspace_memory_finish;
mod agent_model_validation;

#[path = "boundary/agent_worktree_recovery.rs"]
mod agent_worktree_recovery;

mod remove_workspace_identity;
mod remove_workspace_offline;
mod start_agent_memory;


mod remove_workspace_store;

mod remove_workspace_child_work;

mod start_agent_registry;

mod start_agent_staged;

mod start_agent_publication;
mod start_agent_enrollment;




mod start_agent_rules;

mod workspace_displacement;

mod workspace_native_pin;

#[path = "boundary/receiver_claim_rules.rs"]
mod receiver_claim_rules;

#[path = "boundary/receiver_custody_rules.rs"]
mod receiver_custody_rules;
