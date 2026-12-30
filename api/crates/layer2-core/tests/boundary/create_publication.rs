use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::{lease::OpExecPhase, status::SandboxStatus};
use layer2_core::sandbox::store::create_publication_rules::{
    create_failure_description, create_success_revision,
};

#[test]
fn only_the_exact_executing_create_advances_the_parent() {
    use OpExecPhase::{Executing, FencingRollback};
    use SandboxStatus::{Active, Provisioning};

    assert_eq!(
        create_success_revision("a", "a", Provisioning, Executing, 1, 7),
        Some(8)
    );
    assert_eq!(
        create_success_revision("a", "b", Provisioning, Executing, 1, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Active, Executing, 1, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Provisioning, FencingRollback, 1, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Provisioning, Executing, 2, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Provisioning, Executing, 1, u64::MAX),
        None
    );
}

#[test]
fn rollback_keeps_each_exact_create_diagnostic() {
    assert_eq!(
        create_failure_description(RollbackCause::Deadline),
        (
            "sandbox_create_timeout",
            "Sandbox creation did not complete"
        )
    );
    assert_eq!(
        create_failure_description(RollbackCause::EffectRefused),
        (
            "sandbox_create_refused",
            "Sandbox creation did not complete"
        )
    );
    assert_eq!(
        create_failure_description(RollbackCause::CreateCredentialExpiry),
        (
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin"
        )
    );
}

#[test]
fn prepared_custody_keeps_the_original_generation_and_advances_the_warm_fence() {
    use layer2_core::sandbox::store::create_publication_rules::prepared_create_custody;

    assert_eq!(prepared_create_custody(Some(1), 1, None), Some((1, 1)));
    assert_eq!(prepared_create_custody(Some(2), 2, Some(7)), Some((2, 8)));
    assert_eq!(prepared_create_custody(None, 2, Some(7)), None);
    assert_eq!(prepared_create_custody(Some(0), 0, Some(7)), None);
    assert_eq!(prepared_create_custody(Some(2), 3, Some(7)), None);
    assert_eq!(prepared_create_custody(Some(2), 2, Some(0)), None);
    assert_eq!(
        prepared_create_custody(Some(2), 2, Some(i64::MAX as u64 - 2)),
        Some((2, i64::MAX as u64 - 1))
    );
    assert_eq!(
        prepared_create_custody(Some(2), 2, Some(i64::MAX as u64 - 1)),
        None
    );
    assert_eq!(prepared_create_custody(Some(2), 2, Some(u64::MAX)), None);
}

#[test]
fn prepared_child_fence_keeps_historical_admission_and_the_current_floor() {
    use layer2_core::sandbox::store::create_publication_rules::prepared_child_fence;

    assert_eq!(prepared_child_fence(0), 2);
    assert_eq!(prepared_child_fence(1), 1);
    assert_eq!(prepared_child_fence(2), 2);
    assert_eq!(prepared_child_fence(3), 2);
    assert_eq!(prepared_child_fence(4), 3);
    assert_eq!(prepared_child_fence(u64::MAX), u64::MAX - 1);
}

#[test]
fn numbered_prepared_takeover_advances_only_replacement_epoch() {
    use layer2_core::sandbox::store::create_publication_rules::prepared_claim_epoch;
    assert_eq!(prepared_claim_epoch("worker", "worker", 1), Some(1));
    assert_eq!(prepared_claim_epoch("worker", "other", 1), Some(2));
    assert_eq!(prepared_claim_epoch("worker", "", 1), None);
    assert_eq!(prepared_claim_epoch("worker", "worker", 0), None);
    let limit = i64::MAX as u64;
    assert_eq!(prepared_claim_epoch("worker", "worker", limit), Some(limit));
    assert_eq!(prepared_claim_epoch("worker", "other", limit), None);
}

#[test]
fn prepared_marker_keeps_the_first_cause_and_the_exact_deadline() {
    use layer2_core::sandbox::store::create_publication_rules::{
        prepared_rollback_marker as mark, PreparedMarker,
    };
    use OpExecPhase::{Executing, FencingRollback};
    use RollbackCause::{CreateCredentialExpiry, Deadline, EffectRefused};

    assert_eq!(
        mark(Executing, 20, 15, 14, None, Some(Deadline)),
        PreparedMarker::Superseded
    );
    assert_eq!(
        mark(Executing, 20, 15, 15, None, Some(Deadline)),
        PreparedMarker::Install(Deadline)
    );
    assert_eq!(
        mark(Executing, 20, 15, 20, None, Some(EffectRefused)),
        PreparedMarker::Superseded
    );
    assert_eq!(
        mark(Executing, 20, 15, 14, None, Some(CreateCredentialExpiry)),
        PreparedMarker::Install(CreateCredentialExpiry)
    );
    assert_eq!(
        mark(
            FencingRollback,
            20,
            15,
            15,
            Some(EffectRefused),
            Some(Deadline)
        ),
        PreparedMarker::Replay(EffectRefused)
    );
    assert_eq!(
        mark(FencingRollback, 20, 15, 15, None, Some(Deadline)),
        PreparedMarker::Corrupt
    );
}

#[test]
fn prepared_terminal_uses_the_current_phase_and_exclusive_expiry() {
    use layer2_core::sandbox::store::create_publication_rules::prepared_terminal_live as live;
    use OpExecPhase::{Executing, FencingRollback};

    assert!(live(Executing, Executing, 20, 15, 14));
    assert!(!live(Executing, Executing, 20, 15, 15));
    assert!(!live(Executing, FencingRollback, 20, 15, 14));
    assert!(live(FencingRollback, FencingRollback, 20, 15, 15));
    assert!(!live(FencingRollback, FencingRollback, 20, 15, 20));
}

#[test]
fn prepared_child_requires_every_reserved_identity() {
    use layer2_core::sandbox::store::create_publication_rules::{
        prepared_admission_lineage as admit, PreparedChildIdentity,
    };
    let reserved = || PreparedChildIdentity {
        lifecycle: Some("op"),
        owner: "owner",
        workspace: "w",
        worktree: "t",
        agent: "a",
    };
    assert!(admit(reserved(), reserved()));
    for other in [
        PreparedChildIdentity {
            lifecycle: None,
            ..reserved()
        },
        PreparedChildIdentity {
            lifecycle: Some("other"),
            ..reserved()
        },
        PreparedChildIdentity {
            owner: "other",
            ..reserved()
        },
        PreparedChildIdentity {
            workspace: "other",
            ..reserved()
        },
        PreparedChildIdentity {
            worktree: "other",
            ..reserved()
        },
        PreparedChildIdentity {
            agent: "other",
            ..reserved()
        },
    ] {
        assert!(!admit(reserved(), other));
    }
    assert!(!admit(
        PreparedChildIdentity {
            lifecycle: None,
            ..reserved()
        },
        reserved()
    ));
}

#[test]
fn prepared_stage_requires_ready_directory_exact_event_and_digest() {
    use layer2_core::sandbox::store::create_publication_rules::prepared_stage_inputs as stage;
    assert!(stage(Some("project"), true, "claimed", "claimed", "a", "a"));
    assert!(!stage(None, true, "claimed", "claimed", "a", "a"));
    assert!(!stage(
        Some("project"),
        false,
        "claimed",
        "claimed",
        "a",
        "a"
    ));
    assert!(!stage(Some("project"), true, "claimed", "other", "a", "a"));
    assert!(!stage(
        Some("project"),
        true,
        "claimed",
        "claimed",
        "a",
        "b"
    ));
}

#[test]
fn prepared_command_advances_only_its_untouched_queued_slot() {
    use cma_conversation_types::sandbox::agent_io::AgentResponseStatus::{Failed, Queued};
    use layer2_core::sandbox::store::create_publication_rules::{
        prepared_command_revision as advance, PreparedCommandWork,
    };
    let clean = || PreparedCommandWork {
        deferred_attempts: 0,
        leased: false,
        dispatched: false,
        failed: false,
        observed: false,
    };
    let slot = Some("id");
    assert_eq!(
        advance("id", slot, Queued, 1, None, false, clean()),
        Some(2)
    );
    assert_eq!(
        advance("id", Some("foreign"), Queued, 1, None, false, clean()),
        None
    );
    assert_eq!(advance("id", None, Queued, 1, None, false, clean()), None);
    assert_eq!(advance("id", slot, Failed, 1, None, false, clean()), None);
    assert_eq!(
        advance("id", slot, Queued, 1, Some(2), false, clean()),
        None
    );
    assert_eq!(advance("id", slot, Queued, 1, None, true, clean()), None);
    assert_eq!(
        advance("id", slot, Queued, u64::MAX, None, false, clean()),
        None
    );
    for work in [
        PreparedCommandWork {
            deferred_attempts: 1,
            ..clean()
        },
        PreparedCommandWork {
            leased: true,
            ..clean()
        },
        PreparedCommandWork {
            dispatched: true,
            ..clean()
        },
        PreparedCommandWork {
            failed: true,
            ..clean()
        },
        PreparedCommandWork {
            observed: true,
            ..clean()
        },
    ] {
        assert_eq!(advance("id", slot, Queued, 1, None, false, work), None);
    }
}

#[test]
fn prepared_cleanup_requires_one_exact_native_member() {
    use layer2_core::sandbox::store::create_publication_rules::{
        prepared_cleanup_member as observed, PreparedCleanupMember,
    };
    let target = ("member", "uid", "pvc");
    let exact = PreparedCleanupMember {
        name: target.0,
        sandbox_uid: target.1,
        pvc_uid: Some(target.2),
    };
    let split = [
        PreparedCleanupMember {
            pvc_uid: Some("different-pvc"),
            ..exact
        },
        PreparedCleanupMember {
            name: "different-member",
            ..exact
        },
    ];
    assert_eq!(observed(target, &split), None);
    assert_eq!(observed(("member", "different-uid", "pvc"), &[exact]), None);
    assert_eq!(
        observed(
            target,
            &[PreparedCleanupMember {
                pvc_uid: None,
                ..exact
            }]
        ),
        None
    );
    assert_eq!(observed(target, &[split[0], exact, exact]), Some(1));
    assert_eq!(observed(target, &[]), None);
}

#[test]
fn prepared_forward_replay_reads_only_its_active_record() {
    use layer2_core::sandbox::store::create_publication_rules::{
        prepared_forward_readback as readback, PreparedTerminal,
    };
    let forward: PreparedTerminal<u8, u8, u8> = PreparedTerminal::Succeeded {
        credential: 3,
        resources: 5,
    };
    let rollback: PreparedTerminal<u8, u8, u8> = PreparedTerminal::RolledBack {
        cause: RollbackCause::Deadline,
        release: 7,
    };
    assert_eq!(readback(SandboxStatus::Active, &forward), Some((&3, &5)));
    assert_eq!(readback(SandboxStatus::Paused, &forward), None);
    assert_eq!(readback(SandboxStatus::Active, &rollback), None);
}

#[test]
fn prepared_rollback_replay_reads_only_its_failed_cause() {
    use layer2_core::sandbox::store::create_publication_rules::{
        prepared_rollback_readback as readback, PreparedTerminal,
    };
    let rollback: PreparedTerminal<u8, u8, u8> = PreparedTerminal::RolledBack {
        cause: RollbackCause::Deadline,
        release: 7,
    };
    let forward = PreparedTerminal::<u8, u8, u8>::Succeeded {
        credential: 3,
        resources: 5,
    };
    assert!(readback(
        SandboxStatus::Failed,
        &rollback,
        RollbackCause::Deadline
    ));
    assert!(!readback(
        SandboxStatus::Failed,
        &rollback,
        RollbackCause::EffectRefused
    ));
    assert!(!readback(
        SandboxStatus::Provisioning,
        &rollback,
        RollbackCause::Deadline
    ));
    assert!(!readback(
        SandboxStatus::Failed,
        &forward,
        RollbackCause::Deadline
    ));
}
