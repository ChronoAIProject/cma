use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_forward_revision, create_publication_retry, create_publication_timestamp,
    create_replay_outcome, create_replay_start, create_reservation_recovery,
    create_rollback_startup, create_slot_release_origin, CreatePublicationAttempt,
    CreateReplayCustody, CreateReplayOutcome, CreateReplayRead, CreateReplayStart,
    CreateReservationRecovery, CreateRetryObservation, CreateRetryStep,
};
use cma_operation_runner::fenced_timeout::create_terminal_store_rules::{
    create_prior_session_action, create_prior_session_shape, create_publication_guard,
    create_reservation_write, create_unmatched_reservation, CreatePriorSessionAction,
    CreatePriorSessionObservation, CreatePublicationGuard, CreatePublicationGuardStep,
    CreateReservationWrite, CreateUnmatchedReservation,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::SandboxStatus,
};

#[test]
fn publication_checks_the_same_reservation_before_start_and_staging() {
    use CreatePublicationGuard::{BeforeStart, InSnapshot};
    use CreatePublicationGuardStep::{Refuse, Stage, Start};

    let same = |left: &u64, right: &u64| left == right;
    for (held_under_live_custody, expected) in [(true, Start), (false, Refuse)] {
        assert_eq!(
            create_publication_guard(
                BeforeStart {
                    held_under_live_custody
                },
                same
            ),
            expected
        );
    }

    let original = 17;
    for (observed, step) in [
        (Some(&original), Stage),
        (Some(&18), Refuse),
        (None, Refuse),
    ] {
        assert_eq!(
            create_publication_guard(
                InSnapshot {
                    expected: &original,
                    observed
                },
                same
            ),
            step
        );
    }
}

#[test]
fn prior_publication_session_ends_only_for_exact_recovered_authority() {
    for (fields, width, valid) in [
        (1, Some(16), true),
        (1, Some(15), false),
        (2, Some(16), false),
        (1, None, false),
    ] {
        assert_eq!(create_prior_session_shape(fields, width), valid);
    }
    use CreatePriorSessionAction::{End, Replace, Withhold};
    use CreatePriorSessionObservation::{Authority, Ended};

    let plan = create_prior_session_action::<u64>;
    assert_eq!(
        plan(Authority {
            recoverable: false,
            different_session: Some(7)
        }),
        Withhold
    );
    assert_eq!(
        plan(Authority {
            recoverable: true,
            different_session: Some(7)
        }),
        End(7)
    );
    assert_eq!(
        plan(Authority {
            recoverable: true,
            different_session: None
        }),
        Replace
    );
    assert_eq!(plan(Ended(false)), Withhold);
    assert_eq!(plan(Ended(true)), Replace);
}

#[test]
fn forward_revision_is_checked_under_the_original_parent() {
    use OpExecPhase::{Executing, FencingRollback};
    use SandboxStatus::{Active, Provisioning};

    for (parent, phase, status, generation, revision, expected) in [
        ("original", Executing, Provisioning, 1, 40, Some(41)),
        (
            "original",
            Executing,
            Provisioning,
            1,
            u64::MAX - 1,
            Some(u64::MAX),
        ),
        ("original", Executing, Provisioning, 1, u64::MAX, None),
        ("foreign", Executing, Provisioning, 1, 40, None),
        ("original", FencingRollback, Provisioning, 1, 40, None),
        ("original", Executing, Active, 1, 40, None),
        ("original", Executing, Provisioning, 0, 40, None),
        ("original", Executing, Provisioning, 2, 40, None),
    ] {
        assert_eq!(
            create_forward_revision("original", parent, phase, status, generation, revision),
            expected,
        );
    }
}

#[test]
fn contention_retry_stops_at_the_original_deadline() {
    use CreateRetryObservation::{AfterSleep, BeforeDelay, BeforeSleep};
    use CreateRetryStep::{ReadDelay, Retry, Sleep, Stop};

    for (attempt, deadline, observation, step) in [
        (2, 31_000, BeforeDelay, ReadDelay),
        (3, 31_000, BeforeDelay, Stop),
        (
            2,
            31_000,
            BeforeSleep {
                now_ms: 30_979,
                delay_ms: 20,
            },
            Sleep,
        ),
        (
            2,
            31_000,
            BeforeSleep {
                now_ms: 30_980,
                delay_ms: 20,
            },
            Stop,
        ),
        (2, 31_000, AfterSleep { now_ms: 30_999 }, Retry),
        (2, 31_000, AfterSleep { now_ms: 31_000 }, Stop),
        (
            2,
            i64::MAX,
            BeforeSleep {
                now_ms: i64::MAX,
                delay_ms: 1,
            },
            Stop,
        ),
        (
            2,
            i64::MIN,
            BeforeSleep {
                now_ms: i64::MIN,
                delay_ms: -1,
            },
            Stop,
        ),
    ] {
        assert_eq!(
            create_publication_retry(attempt, 3, deadline, observation),
            step,
        );
    }
}

#[test]
fn terminal_readback_refuses_another_writer_before_receipt_lookup() {
    assert_eq!(create_replay_start(18, None), CreateReplayStart::Superseded);
    assert_eq!(
        create_replay_start(18, Some(17)),
        CreateReplayStart::StaleFence
    );
    assert_eq!(
        create_replay_start(18, Some(18)),
        CreateReplayStart::ReadReceipt
    );
    assert_eq!(
        create_replay_start(18, Some(19)),
        CreateReplayStart::StaleFence
    );
}

#[test]
fn terminal_readback_binds_the_second_read_and_retains_an_unsettled_session() {
    use CreateReplayOutcome::{Corrupt, Replayed, Superseded, Withheld};
    use CreateReplayRead::{Match, Miss, MissingLease};

    let lease = CreateReplayCustody {
        operation: "create",
        kind: MajorOpKind::ClaimPreparedSandbox,
        owner: "current",
        fence: 18,
        phase: OpExecPhase::Executing,
    };
    let changed_owner = CreateReplayCustody {
        owner: "different",
        ..lease
    };
    let changed_phase = CreateReplayCustody {
        phase: OpExecPhase::FencingRollback,
        ..lease
    };
    for (read, expected) in [
        (MissingLease, Corrupt),
        (
            Match {
                lease,
                terminal_fence: Some(18),
            },
            Replayed,
        ),
        (
            Match {
                lease: changed_owner,
                terminal_fence: Some(18),
            },
            Corrupt,
        ),
        (
            Match {
                lease: changed_phase,
                terminal_fence: Some(18),
            },
            Corrupt,
        ),
        (
            Match {
                lease,
                terminal_fence: Some(17),
            },
            Corrupt,
        ),
        (
            Miss {
                terminal_fence: None,
                holds_reservation: true,
            },
            Withheld,
        ),
        (
            Miss {
                terminal_fence: None,
                holds_reservation: false,
            },
            Superseded,
        ),
        (
            Miss {
                terminal_fence: Some(18),
                holds_reservation: true,
            },
            Superseded,
        ),
    ] {
        assert_eq!(create_replay_outcome(lease, read), expected);
    }
}

#[test]
fn publication_time_comes_from_the_original_terminal() {
    let proposed = "2027-01-02T01:02:03Z";
    let committed = "2027-01-02T01:00:00Z";
    assert_eq!(
        create_publication_timestamp::<&str>(proposed, None),
        Ok(proposed)
    );
    assert_eq!(
        create_publication_timestamp::<&str>(proposed, Some(Ok(committed))),
        Ok(committed)
    );
    assert_eq!(
        create_publication_timestamp(proposed, Some(Err("bad stored timestamp"))),
        Err("bad stored timestamp")
    );
}

#[test]
fn rollback_requires_the_original_prepared_startup_witness() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};
    use SandboxStatus::{Failed, Provisioning};

    for (parent, status, kind, startup, expected) in [
        (
            "parent",
            Provisioning,
            ClaimPreparedSandbox,
            Some(73),
            Some(Some(73)),
        ),
        ("parent", Provisioning, ClaimPreparedSandbox, None, None),
        ("parent", Provisioning, ProvisionSandbox, Some(73), None),
        ("parent", Provisioning, ProvisionSandbox, None, Some(None)),
        ("other", Provisioning, ClaimPreparedSandbox, Some(73), None),
        ("parent", Failed, ClaimPreparedSandbox, Some(73), None),
    ] {
        assert_eq!(
            create_rollback_startup("parent", parent, status, kind, startup),
            expected
        );
    }
}

#[test]
fn rollback_releases_only_the_original_create_slot() {
    use MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox, ReviveSandbox};
    use OpExecPhase::{Executing, FencingRollback};

    let parent = OperationResource::Sandbox;
    let child = OperationResource::Workspace("workspace".into());
    for (resource, kind, phase, operation, admitted, current, expected) in [
        (
            &parent,
            ProvisionSandbox,
            FencingRollback,
            "create",
            17,
            18,
            Some(("create", 17)),
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "claim",
            18,
            18,
            Some(("claim", 18)),
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "claim",
            19,
            18,
            None,
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "claim",
            0,
            18,
            None,
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            FencingRollback,
            "",
            17,
            18,
            None,
        ),
        (
            &parent,
            ClaimPreparedSandbox,
            Executing,
            "claim",
            17,
            18,
            None,
        ),
        (
            &parent,
            ReviveSandbox,
            FencingRollback,
            "claim",
            17,
            18,
            None,
        ),
        (
            &child,
            ProvisionSandbox,
            FencingRollback,
            "create",
            17,
            18,
            None,
        ),
    ] {
        assert_eq!(
            create_slot_release_origin(resource, kind, phase, operation, admitted, current),
            expected,
        );
    }
}

#[test]
fn reservation_recovery_requires_current_or_older_custody_and_the_original_operation() {
    use CreateReservationRecovery::{CheckRunning, Invalid, Recover, Withhold};

    let current = CreatePublicationAttempt {
        operation: "create",
        member: "current",
        fence: 18,
        epoch: 10,
        deadline_ms: 31_000,
    };
    let older = CreatePublicationAttempt {
        member: "old",
        fence: 17,
        ..current
    };
    let wrong_deadline = CreatePublicationAttempt {
        deadline_ms: 31_001,
        ..older
    };
    let foreign_at_same_fence = CreatePublicationAttempt { fence: 18, ..older };
    let future_epoch = CreatePublicationAttempt {
        epoch: 11,
        ..current
    };
    let wrong_operation = CreatePublicationAttempt {
        operation: "another",
        ..older
    };
    let invalid = CreatePublicationAttempt { epoch: 0, ..older };
    for (earlier, running, expected) in [
        (older, None, CheckRunning),
        (older, Some(false), Recover),
        (older, Some(true), Withhold),
        (current, Some(false), Recover),
        (wrong_deadline, None, CheckRunning),
        (wrong_deadline, Some(false), Withhold),
        (wrong_operation, Some(false), Withhold),
        (foreign_at_same_fence, None, Withhold),
        (future_epoch, None, Withhold),
        (invalid, None, Invalid),
    ] {
        assert_eq!(
            create_reservation_recovery(current, earlier, running),
            expected
        );
    }
}

#[test]
fn reservation_cas_miss_reads_custody_but_a_write_failure_withholds() {
    let outcome = create_reservation_write::<u64, &str>;
    assert_eq!(outcome(Ok(Some(17))), CreateReservationWrite::Reserved);
    assert_eq!(outcome(Ok(None)), CreateReservationWrite::ReadCustody);
    assert_eq!(
        outcome(Err("ambiguous write")),
        CreateReservationWrite::Failed("ambiguous write")
    );
    assert_eq!(
        create_unmatched_reservation(true),
        CreateUnmatchedReservation::Withhold
    );
    assert_eq!(
        create_unmatched_reservation(false),
        CreateUnmatchedReservation::ReadTerminal
    );
}
