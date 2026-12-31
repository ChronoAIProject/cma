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

#[path = "ownership/configuration.rs"]
mod configuration;

#[path = "drain_episode_boundary.rs"]
mod drain_episode;
mod outcome_cases;
mod receiver_cases;
mod fenced_timeout;

mod ownership;
mod legacy_drain;
mod contained_drain;
mod containment;
mod manager_renewal;
mod shard_lifecycle;
mod receiver_containment;

#[path = "ownership/cleanup_pacing.rs"]
mod cleanup_pacing;

#[path = "ownership/local_validity.rs"]
mod local_validity;

#[path = "ownership/lease_operation.rs"]
mod lease_operation;

#[path = "ownership/receiver_binding.rs"]
mod receiver_binding;

#[path = "ownership/coordinator_reconciliation.rs"]
mod coordinator_reconciliation;

#[path = "ownership/lifecycle_transition.rs"]
mod lifecycle_transition;
#[path = "ownership/record_cases.rs"]
mod record_cases;

#[path = "ownership/inactive_retirement.rs"]
mod retirement;

mod receiver_maintenance;
mod removal_receipt;
mod workspace_parent;
mod routing_cases;
#[path = "boundary/writer.rs"]
mod writer;
#[path = "boundary/work_telemetry.rs"]
mod work_telemetry;
mod retry_schedule;

#[path = "boundary/agent_create_end.rs"]
mod agent_create_end;

#[path = "ownership/workspace_attempt.rs"]
mod workspace_attempt;

#[path = "ownership/workspace_publication.rs"]
mod workspace_publication;

#[path = "ownership/acquisition_rules.rs"]
mod acquisition_rules;

#[path = "ownership/store_renewal_rules.rs"]
mod store_renewal_rules;

#[path = "ownership/store_forwards.rs"]
mod store_forwards;
#[path = "ownership/store_defaults.rs"]
mod store_defaults;

#[path = "ownership/coordinator_rules.rs"]
mod coordinator_rules;
#[path = "ownership/transport_rules.rs"]
mod transport_rules;
#[path = "ownership/diagnostic_rules.rs"]
mod diagnostic_rules;
#[path = "ownership/readiness_rules.rs"]
mod readiness_rules;
#[path = "ownership/settlement_rules.rs"]
mod settlement_rules;
#[path = "ownership/handoff_rules.rs"]
mod handoff_rules;
#[path = "ownership/acquire_rules.rs"]
mod acquire_rules;
#[path = "ownership/effect_owner_rules.rs"]
mod effect_owner_rules;
#[path = "ownership/local_custody_rules.rs"]
mod local_custody_rules;
#[path = "ownership/maintenance_rules.rs"]
mod maintenance_rules;
#[path = "ownership/member_view_rules.rs"]
mod member_view_rules;

#[path = "ownership/member_store_rules.rs"]
mod member_store_rules;

#[path = "ownership/member_turns.rs"]
mod member_turns;

#[path = "ownership/member_session_rules.rs"]
mod member_session_rules;

#[path = "ownership/challenge_renewal.rs"]
mod challenge_renewal;

#[path = "ownership/failure_record.rs"]
mod failure_record;

#[path = "ownership/owner_observation.rs"]
mod owner_observation;

#[path = "ownership/membership_lifecycle.rs"]
mod membership_lifecycle;

#[path = "ownership/acquisition_ops.rs"]
mod acquisition_ops;

#[path = "ownership/workspace_renewal.rs"]
mod workspace_renewal;

#[path = "ownership/workspace_target.rs"]
mod workspace_target;

#[path = "ownership/batch_commit.rs"]
mod batch_commit;

#[path = "ownership/incarnation.rs"]
mod incarnation;

#[path = "ownership/renewal_settlement.rs"]
mod renewal_settlement;

#[path = "ownership/batch_observation.rs"]
mod batch_observation;

#[path = "ownership/batch_write.rs"]
mod batch_write;

#[path = "ownership/heartbeat_receipt.rs"]
mod heartbeat_receipt;

#[path = "ownership/membership_watch.rs"]
mod membership_watch;

#[path = "ownership/member_write_diagnostics.rs"]
mod member_write_diagnostics;

#[path = "boundary/receiver_renewal.rs"]
mod receiver_renewal;
