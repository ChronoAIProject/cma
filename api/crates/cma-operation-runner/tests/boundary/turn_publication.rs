use cma_operation_runner::turn_publication::*;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

#[test]
fn input_checks_every_retained_sequence() {
    let change = InputChange {
        logs: &[PublicationLog::Other],
        old_operation: Some(9),
        new_operation: Some(9),
        old_queue: &[3, 7],
        new_queue: &[7, 3],
        old_first_message: Some((1, 2)),
        new_first_message: Some((1, 2)),
    };
    assert!(!claimed_input(change));
    assert!(claimed_input(InputChange {
        new_queue: &[7, 4],
        ..change
    }));
    assert!(claimed_input(InputChange {
        logs: &[PublicationLog::Other, PublicationLog::Input],
        ..change
    }));
    assert!(claimed_input(InputChange {
        new_operation: Some(10),
        ..change
    }));
    assert!(claimed_input(InputChange {
        new_first_message: Some((1, 3)),
        ..change
    }));
    assert!(!claimed_input(InputChange {
        new_operation: None,
        new_first_message: None,
        ..change
    }));
}

#[test]
fn blocked_policy_keeps_only_existing_input() {
    assert!(claimed_timeout_allows(true, false, true));
    assert!(!claimed_timeout_allows(true, true, true));
    assert!(!claimed_timeout_allows(true, false, false));
    assert!(claimed_timeout_allows(false, true, false));
}

#[test]
fn admission_requires_exact_skill_and_exclusive_fence() {
    let bare = ClaimedAdmission {
        work_changed: false,
        skill_admission: false,
        skill: None,
        skill_log: None,
        parent_status: Some(SandboxStatus::Active),
        title_changed: false,
        input: false,
        guard: false,
        settings: false,
        execution: false,
        trigger: false,
    };
    let exact = ClaimedAdmission {
        work_changed: true,
        skill_admission: true,
        skill: Some("read"),
        skill_log: Some(SkillLog {
            id: "read",
            pending: true,
        }),
        guard: true,
        ..bare
    };
    assert_eq!(claimed_admission(bare), ClaimedAdmissionStep::Unguarded);
    assert_eq!(
        claimed_admission(exact),
        ClaimedAdmissionStep::CheckParent(true)
    );
    assert_eq!(
        claimed_admission(ClaimedAdmission {
            guard: true,
            ..bare
        }),
        ClaimedAdmissionStep::CheckParent(false)
    );
    for change in [
        ClaimedAdmission {
            skill_log: Some(SkillLog {
                id: "write",
                pending: true,
            }),
            ..exact
        },
        ClaimedAdmission {
            parent_status: Some(SandboxStatus::Paused),
            ..exact
        },
        ClaimedAdmission {
            settings: true,
            ..exact
        },
        ClaimedAdmission {
            execution: true,
            trigger: true,
            ..exact
        },
        ClaimedAdmission {
            trigger: true,
            ..bare
        },
        ClaimedAdmission {
            input: true,
            ..bare
        },
        ClaimedAdmission {
            work_changed: true,
            ..bare
        },
    ] {
        assert_eq!(claimed_admission(change), ClaimedAdmissionStep::Conflict);
    }
}

#[test]
fn parent_backlinks_outrank_checkpoint_and_checkpoint_outranks_phase() {
    let scope = PublicationScope {
        sandbox: "sandbox",
        owner: "owner",
    };
    let foreign = PublicationScope {
        owner: "wrong",
        ..scope
    };
    let parent = ClaimedParent {
        scope,
        status: SandboxStatus::Paused,
        checkpoint_capture: true,
        queue_recovery: true,
    };
    assert_eq!(
        claimed_parent(None, scope, scope, true),
        ClaimedParentStep::Conflict
    );
    assert_eq!(
        claimed_parent(Some(parent), scope, foreign, true),
        ClaimedParentStep::Conflict
    );
    assert_eq!(
        claimed_parent(Some(parent), scope, scope, false),
        ClaimedParentStep::CheckpointInProgress
    );
    let paused = ClaimedParent {
        checkpoint_capture: false,
        ..parent
    };
    assert_eq!(
        claimed_parent(Some(paused), scope, scope, false),
        ClaimedParentStep::Conflict
    );
    let active = ClaimedParent {
        status: SandboxStatus::Active,
        ..paused
    };
    assert_eq!(
        claimed_parent(Some(active), scope, scope, false),
        ClaimedParentStep::CheckGuard
    );
    let no_recovery = ClaimedParent {
        queue_recovery: false,
        ..active
    };
    assert_eq!(
        claimed_parent(Some(no_recovery), scope, scope, false),
        ClaimedParentStep::Conflict
    );
}

#[test]
fn ordinary_timeout_reads_the_exact_terminal_and_rejects_stray_events() {
    use OrdinaryTimeoutStep::*;
    let logs = [
        PublicationLog::Other,
        PublicationLog::TurnEnd(4),
        PublicationLog::TurnEnd(7),
    ];
    let external = [PublicationLog::Other, PublicationLog::ExternalApproval];
    assert_eq!(
        ordinary_timeout(true, Some(7), Some(7), Some(7), &logs),
        Accept
    );
    assert_eq!(
        ordinary_timeout(true, None, None, None, &external),
        Conflict
    );
    assert_eq!(
        ordinary_timeout(false, None, Some(7), None, &logs),
        Conflict
    );
    assert_eq!(
        ordinary_timeout(false, Some(8), Some(8), None, &logs),
        Conflict
    );
    assert_eq!(
        ordinary_timeout(false, Some(7), Some(7), Some(7), &logs),
        Conflict
    );
    assert_eq!(
        ordinary_timeout(false, Some(7), Some(7), None, &logs),
        Supersede
    );
}

#[test]
fn timeout_replay_skips_the_old_command_only_on_its_own_failed_action() {
    use TimeoutSettlementStep::*;
    let retained = RetainedTimeout {
        action: "settled",
        blocks_dispatch: true,
    };
    let replay = timeout_settlement(Some(retained), "settled", true, &6, &5, |_, _| {
        panic!("exact failed replay reached command comparison")
    });
    assert_eq!(replay, Replay);
    assert_eq!(
        timeout_settlement(Some(retained), "other", true, &6, &5, PartialEq::eq),
        Conflict
    );
    assert_eq!(
        timeout_settlement(Some(retained), "settled", false, &6, &5, PartialEq::eq),
        Conflict
    );
    assert_eq!(
        timeout_settlement(None, "settled", false, &5, &5, PartialEq::eq),
        ReadLane
    );
}

#[test]
fn memory_tail_then_revision_then_sequence_keep_their_exact_refusals() {
    use ClaimedPositionStep::*;
    let current = PublicationPosition {
        status: AgentStatus::Working,
        revision: 5,
        sequence: 7,
        conversation: Some("prompt"),
        generation: Some(3),
    };
    let exact = ClaimedPosition {
        current,
        next: PublicationPosition {
            revision: 6,
            sequence: 8,
            ..current
        },
        log_tail: 7,
        expected_revision: 5,
        expected_sequence: 7,
        count: Some(1),
        timestamp: Some(0),
        generation: 3,
    };
    assert_eq!(claimed_position(exact), CheckAgent);
    assert_eq!(
        claimed_position(ClaimedPosition {
            log_tail: 9,
            expected_revision: u64::MAX,
            ..exact
        }),
        SequenceConflict
    );
    assert_eq!(
        claimed_position(ClaimedPosition {
            expected_revision: u64::MAX,
            expected_sequence: u64::MAX,
            ..exact
        }),
        Conflict
    );
    assert_eq!(
        claimed_position(ClaimedPosition {
            expected_sequence: u64::MAX,
            ..exact
        }),
        SequenceConflict
    );
    assert_eq!(
        claimed_position(ClaimedPosition {
            generation: 4,
            ..exact
        }),
        Conflict
    );
    assert_eq!(
        claimed_position(ClaimedPosition {
            count: None,
            ..exact
        }),
        SequenceConflict
    );
}

#[test]
fn supersession_requires_two_exact_records() {
    assert!(publication_record_matches(
        Some(&2),
        Some(&2),
        PartialEq::eq
    ));
    assert!(!publication_record_matches(
        Some(&2),
        Some(&3),
        PartialEq::eq
    ));
    assert!(!publication_record_matches::<u64, _>(
        None,
        None,
        PartialEq::eq
    ));
    assert!(!publication_record_matches(Some(&2), None, PartialEq::eq));
}

#[test]
fn approvals_preserve_the_last_payload_and_order() {
    let left = ("same wait", 3, "deadline");
    let right = ("another wait", 5, "approved");
    let changed = ("another wait", 5, "denied");
    assert!(approval_publication_matches(
        &[&left, &right],
        &[&left, &right],
        PartialEq::eq
    ));
    assert!(!approval_publication_matches(
        &[&left, &right],
        &[&left, &changed],
        PartialEq::eq
    ));
    assert!(!approval_publication_matches(
        &[&left, &right],
        &[&right, &left],
        PartialEq::eq
    ));
    assert!(!approval_publication_matches(
        &[&left, &right],
        &[&left],
        PartialEq::eq
    ));
}

#[test]
fn recovery_uses_first_unfinished_queue_entry() {
    assert_eq!(claimed_queue_head(&[None, Some(5), Some(7)]), Some(5));
    assert_eq!(claimed_queue_head(&[None, None]), None);
}

#[test]
fn recovery_requires_exact_agent_and_single_log() {
    assert!(claimed_queue_postimage(
        &4,
        &4,
        &7,
        &[7],
        PartialEq::eq,
        PartialEq::eq
    ));
    assert!(!claimed_queue_postimage(
        &4,
        &5,
        &7,
        &[7],
        PartialEq::eq,
        PartialEq::eq
    ));
    assert!(!claimed_queue_postimage(
        &4,
        &4,
        &7,
        &[8],
        PartialEq::eq,
        PartialEq::eq
    ));
    assert!(!claimed_queue_postimage(
        &4,
        &4,
        &7,
        &[7, 9],
        PartialEq::eq,
        PartialEq::eq
    ));
}

#[test]
fn context_refresh_reads_only_its_own_unfinished_commands() {
    use ClaimedContextStep::*;
    let operation = Some(ContextOperation {
        refresh: true,
        dispatch_fenced: true,
    });
    let foreign = ContextCommand {
        agent: "there",
        terminal: false,
    };
    let own = ContextCommand {
        agent: "here",
        terminal: false,
    };
    assert_eq!(claimed_context(true, operation, "here", None), ReadCommands);
    assert_eq!(claimed_context(false, operation, "here", None), Bind);
    assert_eq!(claimed_context(true, None, "here", None), Bind);
    assert_eq!(
        claimed_context(true, operation, "here", Some(&[foreign])),
        Bind
    );
    assert_eq!(
        claimed_context(true, operation, "here", Some(&[foreign, own])),
        Conflict
    );
    assert_eq!(
        claimed_context(
            true,
            operation,
            "here",
            Some(&[
                foreign,
                ContextCommand {
                    terminal: true,
                    ..own
                }
            ])
        ),
        Bind
    );
}
