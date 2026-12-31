use cma_conversation_domain::log_projection::{
    failed_turn_prewrite, final_turn_answer, plan_agent_message_projection, plan_gap_projection,
    plan_native_retirement, plan_owner_projection, plan_queued_origin_effects,
    plan_response_evidence, plan_terminal_projection, plan_turn_title, select_native_projection,
    select_response_turn, select_usage_target, valid_completed_projection,
    valid_generation_projection, valid_issued_steering, valid_metadata_count, valid_metadata_pair,
    valid_native_open_generation, valid_observed_position, valid_observed_source,
    valid_pending_prewrite_position, valid_pending_prewrite_source, valid_projection_followups,
    valid_projection_head, valid_publication_head, valid_publication_stamps,
    valid_response_fact_positions, valid_retained_model, valid_retained_native_id,
    valid_steering_successor, valid_turn_fact_positions, valid_turn_metadata_target,
    validate_turn_fact_evidence, AgentMessageProjection, FirstMessageProjection, GapProjection,
    NativeProjection, NativeRetirement, OwnerProjection, PrewriteEvidence, ProjectionHead,
    PublicationHead, QueuedOriginEffect, ResponseEvidenceEffect, ResponseEvidenceEvent,
    ResponseFactPositions, ResponseTurn, TerminalLogKind, TerminalProjectionOutcome,
    TurnFactEvidence, TurnFactOutcome, TurnFactPositions, TurnFactValidation, TurnTitleProjection,
    UsageTarget,
};

#[test]
fn projection_head_certifies_the_selected_turn_and_task_window() {
    let empty = ProjectionHead {
        through: 0,
        source_head: 0,
        source_active: None,
        active: None,
        completed: None,
        latest: None,
        title: None,
        task_status: None,
        steering: None,
    };
    assert!(valid_projection_head(empty));
    assert!(!valid_projection_head(ProjectionHead {
        task_status: Some(1),
        ..empty
    }));
    let current = ProjectionHead {
        through: 9,
        source_head: 9,
        source_active: Some(6),
        active: Some(6),
        completed: Some(4),
        latest: Some(6),
        title: Some(4),
        task_status: Some(9),
        steering: None,
    };
    assert!(valid_projection_head(current));
    for bad in [
        ProjectionHead {
            task_status: Some(5),
            ..current
        },
        ProjectionHead {
            task_status: Some(10),
            ..current
        },
        ProjectionHead {
            task_status: None,
            ..current
        },
        ProjectionHead {
            source_active: None,
            ..current
        },
        ProjectionHead {
            latest: Some(4),
            ..current
        },
        ProjectionHead {
            title: Some(7),
            ..current
        },
        ProjectionHead {
            source_head: 8,
            ..current
        },
        ProjectionHead {
            steering: Some(9),
            ..current
        },
    ] {
        assert!(!valid_projection_head(bad));
    }
}

#[test]
fn response_evidence_prefers_the_active_turn_without_fallback() {
    use ResponseTurn::{Active, Completed, None as NoTurn};

    for (active, completed, latest, expected) in [
        (Some(8), Some(7), Some(8), Active),
        (None, Some(7), Some(7), Completed),
        (Some(8), Some(7), Some(7), NoTurn),
        (Some(8), None, None, NoTurn),
        (None, Some(7), Some(8), NoTurn),
        (None, None, None, NoTurn),
    ] {
        assert_eq!(select_response_turn(active, completed, latest), expected);
    }
}

#[test]
fn prewrite_failure_is_bound_to_its_turn_head_and_stamp() {
    let previous = Some(PrewriteEvidence {
        operation: 4,
        source: 7,
        stamp: "stamp",
    });
    assert_eq!(failed_turn_prewrite(previous, 5, 8, "stamp"), Some(7));
    assert_eq!(failed_turn_prewrite(previous, 4, 8, "stamp"), None);
    assert_eq!(failed_turn_prewrite(previous, 5, 9, "stamp"), None);
    assert_eq!(failed_turn_prewrite(previous, 5, 8, "stamp "), None);
    assert_eq!(failed_turn_prewrite(None, 5, 8, "stamp"), None);
    assert!(valid_pending_prewrite_position(4, 7, 7, Some(5)));
    assert!(!valid_pending_prewrite_position(4, 7, 8, Some(5)));
    assert!(!valid_pending_prewrite_position(4, 7, 7, Some(6)));
    assert!(!valid_pending_prewrite_position(u64::MAX, 7, 7, None));
}

#[test]
fn pending_failure_checks_the_original_stamp_and_positions() {
    let pending = PrewriteEvidence {
        operation: 4,
        source: 7,
        stamp: "stamp",
    };
    let check = valid_pending_prewrite_source;
    assert!(check(Some(pending), true, 7, Some(5)));
    assert!(check(None, false, 7, None));
    assert!(!check(Some(pending), true, 6, Some(5)));
    assert!(!check(Some(pending), true, 7, Some(6)));
    assert!(!check(Some(pending), true, 7, None));
    assert!(!check(Some(pending), false, 7, Some(5)));
}

#[test]
fn native_generation_evidence_requires_the_highest_distinct_generation() {
    for (opened, retired, latest, valid) in [
        (0, 0, None, true),
        (0, 0, Some(0), false),
        (8, 0, Some(8), true),
        (0, 8, Some(8), false),
        (7, 8, Some(8), true),
        (8, 7, Some(8), true),
        (8, 8, Some(8), false),
        (8, 7, Some(7), false),
        (9_007_199_254_740_991, 0, Some(9_007_199_254_740_991), true),
        (9_007_199_254_740_992, 0, Some(9_007_199_254_740_992), false),
    ] {
        assert_eq!(valid_generation_projection(opened, retired, latest), valid);
    }
    assert!(valid_native_open_generation(None, None, 1));
    assert!(valid_native_open_generation(None, Some(5), 6));
    assert!(!valid_native_open_generation(None, None, 0));
    assert!(!valid_native_open_generation(None, Some(5), 5));
    assert!(!valid_native_open_generation(Some(7), Some(5), 6));
}

#[test]
fn native_retirement_preserves_the_exact_generation_and_refusal() {
    use NativeRetirement::{Advance, MissingIdentity, Refused};
    for (active, current, prior, next, result) in [
        (Some(2), None, 8, 9, MissingIdentity),
        (None, Some(8), 8, 9, Advance { generation: 9 }),
        (Some(2), Some(8), 8, 9, Refused),
        (None, Some(7), 8, 9, Refused),
        (None, Some(8), 8, 10, Refused),
        (None, Some(u64::MAX), u64::MAX, 0, Refused),
    ] {
        assert_eq!(plan_native_retirement(active, current, prior, next), result);
    }
}

#[test]
fn publication_requires_one_exact_source_stamp() {
    let stamp = "2026-01-01T00:00:00Z";
    assert!(valid_publication_stamps(&[]));
    assert!(valid_publication_stamps(&[stamp]));
    assert!(valid_publication_stamps(&[stamp; 64]));
    assert!(!valid_publication_stamps(&[
        stamp,
        "2026-01-01T00:00:00+00:00"
    ]));
    assert!(!valid_publication_stamps(&[
        stamp,
        stamp,
        "2026-01-01T00:00:01Z"
    ]));
}

fn head() -> PublicationHead<'static> {
    PublicationHead {
        agent: "agt_original",
        owner: "original-owner",
        sandbox: "sbx_original",
        workspace: "wks_original",
        created_at: "2026-01-01T00:00:00Z",
        creation_key: "original-key",
        creation_fingerprint: "original-fingerprint",
        creation_worktree: "wkt_original",
        revision: 7,
        sequence: 11,
    }
}

#[test]
fn steering_fence_requires_the_next_same_stamp_owner_message() {
    for (fence, sequence, stamp, owner_message, permitted) in [
        (None, 0, "", false, true),
        (Some((3, "stamp")), 4, "stamp", true, true),
        (Some((3, "stamp")), 3, "stamp", true, false),
        (Some((3, "stamp")), 5, "stamp", true, false),
        (Some((3, "stamp")), 4, "next", true, false),
        (Some((3, "stamp")), 4, "stamp", false, false),
        (Some((u64::MAX, "stamp")), 0, "stamp", true, false),
    ] {
        assert_eq!(
            valid_steering_successor(fence, sequence, stamp, owner_message),
            permitted
        );
    }
}

#[test]
fn observed_rows_require_the_original_agent_and_safe_successor() {
    for (row_agent, through, sequence, permitted) in [
        ("agt", 0, 0, false),
        ("agt", 0, 1, true),
        ("agt", 0, 2, false),
        ("Agt", 0, 1, false),
        ("agt", 9_007_199_254_740_990, 9_007_199_254_740_991, true),
        ("agt", 9_007_199_254_740_991, 9_007_199_254_740_992, false),
        ("agt", u64::MAX, 0, false),
    ] {
        assert_eq!(
            valid_observed_position("agt", row_agent, through, sequence),
            permitted
        );
    }
}

#[test]
fn one_source_identity_and_exact_batch_head() {
    for (next, rows, permitted) in [
        (head(), 0, true),
        (
            PublicationHead {
                sequence: 75,
                ..head()
            },
            64,
            true,
        ),
        (
            PublicationHead {
                sequence: 76,
                ..head()
            },
            65,
            false,
        ),
        (
            PublicationHead {
                sequence: 13,
                ..head()
            },
            1,
            false,
        ),
        (
            PublicationHead {
                revision: 6,
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                agent: "agt_other",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                owner: "other-owner",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                sandbox: "sbx_other",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                workspace: "wks_other",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                created_at: "2026-01-02T00:00:00Z",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                creation_key: "other-key",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                creation_fingerprint: "other-fingerprint",
                ..head()
            },
            0,
            false,
        ),
        (
            PublicationHead {
                creation_worktree: "wkt_other",
                ..head()
            },
            0,
            false,
        ),
    ] {
        assert_eq!(valid_publication_head(head(), next, rows), permitted);
    }
    assert!(!valid_publication_head(
        PublicationHead {
            sequence: u64::MAX,
            ..head()
        },
        PublicationHead {
            sequence: 0,
            ..head()
        },
        1,
    ));
}

#[test]
fn projection_followups_require_committed_positions_and_an_active_plan() {
    for (active, commands, plan, metadata, valid) in [
        (None, None, None, None, true),
        (None, Some(1), None, Some(9), true),
        (Some(6), Some(9), Some(9), Some(1), true),
        (Some(6), None, Some(6), None, false),
        (None, None, Some(7), None, false),
        (Some(6), None, Some(10), None, false),
        (Some(6), None, Some(0), None, false),
        (None, Some(0), None, None, false),
        (None, Some(10), None, None, false),
        (None, None, None, Some(0), false),
        (None, None, None, Some(10), false),
    ] {
        assert_eq!(
            valid_projection_followups(9, active, commands, plan, metadata),
            valid
        );
    }
}

#[test]
fn completed_projection_requires_terminal_and_earlier_turn() {
    for (terminal, latest, active, valid) in [
        (Some(9), Some(6), None, true),
        (Some(9), Some(7), Some(7), true),
        (None, Some(6), None, false),
        (Some(9), None, None, false),
        (Some(9), Some(5), None, false),
        (Some(9), Some(6), Some(6), false),
    ] {
        assert_eq!(
            valid_completed_projection(6, terminal, latest, active),
            valid
        );
    }
}

#[test]
fn native_projection_preserves_published_identity_and_first_open_refusals() {
    use NativeProjection::{Confirmed, Duplicate, Mismatch, ValidateUnpublished};

    for (id, generation, logged, duplicate, expected) in [
        (None, None, None, false, Confirmed),
        (Some("native"), None, None, true, Confirmed),
        (None, Some(1), None, true, Confirmed),
        (None, Some(1), Some(("native", 1)), false, Mismatch),
        (
            Some("native"),
            Some(3),
            Some(("native", 3)),
            true,
            Confirmed,
        ),
        (
            Some("native"),
            Some(3),
            Some(("native", 1)),
            false,
            Mismatch,
        ),
        (
            Some("native"),
            Some(3),
            Some(("native ", 3)),
            false,
            Mismatch,
        ),
        (Some("native"), Some(1), None, false, ValidateUnpublished),
        (Some("native"), Some(1), None, true, Duplicate),
        (Some("native"), Some(2), None, false, Mismatch),
        (Some("\u{2003}\t"), Some(1), None, true, Mismatch),
        (Some(""), Some(1), Some(("", 1)), false, Confirmed),
    ] {
        assert_eq!(
            select_native_projection(id, generation, logged, duplicate),
            expected
        );
    }
}

#[test]
fn indexed_owner_rows_respect_capacity_and_steering_order() {
    use OwnerProjection::{Duplicate, Initial, Queue, QueueFull, Steering};

    for (active, steering, queued, expected) in [
        (None, false, 63, Queue { sequence: 9 }),
        (None, true, 64, QueueFull),
        (
            Some((7, None)),
            false,
            64,
            Initial {
                turn: 7,
                sequence: 9,
            },
        ),
        (Some((7, Some(8))), false, 0, Duplicate),
        (
            Some((7, Some(8))),
            true,
            64,
            Steering {
                turn: 7,
                sequence: 9,
            },
        ),
        (
            Some((7, None)),
            true,
            0,
            Steering {
                turn: 7,
                sequence: 9,
            },
        ),
    ] {
        assert_eq!(
            plan_owner_projection(active, steering, queued, 64, 9),
            expected
        );
    }
}

#[test]
fn indexed_terminals_use_the_active_owner_turn_and_original_outcome() {
    use TerminalLogKind::{Completed, Interrupted};
    let failure = TerminalLogKind::Failed {
        class: "supplied",
        detail: "failure",
    };
    use TerminalProjectionOutcome as Outcome;

    for (active, kind, expected) in [
        (
            Some((7, Some(8), 0)),
            Completed,
            Some((true, Outcome::Completed)),
        ),
        (
            Some((7, Some(8), 2)),
            Completed,
            Some((true, Outcome::IncompleteOutput { lost_frames: 2 })),
        ),
        (
            Some((7, Some(8), 2)),
            failure,
            Some((
                false,
                Outcome::Failed {
                    class: "supplied",
                    detail: "failure",
                },
            )),
        ),
        (
            Some((7, Some(8), 2)),
            Interrupted,
            Some((false, Outcome::Interrupted)),
        ),
        (Some((7, None, 2)), failure, None),
        (Some((6, Some(8), 0)), Completed, None),
        (None, Completed, None),
    ] {
        assert_eq!(
            plan_terminal_projection(active, 7, 9, "stamp", kind).map(|plan| (
                plan.end,
                plan.stamp,
                plan.source_completed,
                plan.outcome
            )),
            expected.map(|(source_completed, outcome)| (9, "stamp", source_completed, outcome)),
        );
    }
}

#[test]
fn title_projection_keeps_setup_and_queued_custody() {
    let setup = FirstMessageProjection {
        is_task: false,
        turn_sequence: Some(7),
    };
    let missing_setup = FirstMessageProjection {
        turn_sequence: None,
        ..setup
    };
    let task = FirstMessageProjection {
        is_task: true,
        ..setup
    };
    for (previous, turn, first, queued_owner, had_owner_input, title_turn, eligible) in [
        (None, 6, Some(setup), None, false, None, true),
        (None, 7, Some(setup), None, false, None, true),
        (None, 8, Some(setup), None, true, Some(8), true),
        (None, 8, Some(missing_setup), None, true, None, true),
        (None, 8, Some(setup), Some(4), true, Some(8), false),
        (None, 8, Some(task), None, true, Some(8), false),
        (Some(4), 8, None, None, false, Some(4), true),
        (None, 8, None, None, false, Some(8), true),
        (None, 8, None, None, true, Some(8), false),
    ] {
        assert_eq!(
            plan_turn_title(previous, turn, first, queued_owner, had_owner_input),
            TurnTitleProjection {
                title_turn,
                eligible
            },
        );
    }
}

#[test]
fn retained_models_keep_optional_text_and_exact_utf8_limit() {
    assert!(valid_retained_model(None));
    assert!(valid_retained_model(Some("")));
    assert!(valid_retained_model(Some("model version")));
    assert!(valid_retained_model(Some(&"é".repeat(128))));
    assert!(!valid_retained_model(Some(&format!(
        "{}a",
        "é".repeat(128)
    ))));
    assert!(!valid_retained_model(Some("\u{2003}model")));
    assert!(!valid_retained_model(Some("model\u{00a0}")));
    assert!(!valid_retained_model(Some("mo\u{1f}del")));
    assert!(!valid_retained_model(Some("mo\u{7f}del")));
    assert!(!valid_retained_model(Some("mo\u{9f}del")));
    assert!(valid_retained_model(Some("mo\u{200d}del")));
}

#[test]
fn indexed_usage_preserves_active_priority_and_refusals() {
    use UsageTarget::{Active, Completed, TotalOnly, TurnMissing, TurnTokensWithoutTurn};

    for (active, completed, named, input, output, expected) in [
        (Some(5), Some(5), Some(5), 0, 0, Active),
        (Some(7), Some(5), Some(5), 6, 0, Completed),
        (Some(7), Some(5), Some(6), 0, 0, TurnMissing),
        (None, None, Some(6), 0, 0, TurnMissing),
        (Some(7), None, None, 0, 0, TotalOnly),
        (Some(7), None, None, 1, 0, TurnTokensWithoutTurn),
        (Some(7), None, None, 0, 1, TurnTokensWithoutTurn),
    ] {
        assert_eq!(
            select_usage_target(active, completed, named, input, output),
            expected
        );
    }
}

#[test]
fn indexed_steering_fence_needs_exact_operation_and_owner() {
    assert!(valid_issued_steering(8, 8, Some((6, Some(7)))));
    assert!(!valid_issued_steering(8, 8, Some((6, None))));
    assert!(!valid_issued_steering(7, 8, Some((6, Some(7)))));
    assert!(!valid_issued_steering(8, 8, None));
}

#[test]
fn indexed_metadata_requires_the_original_unassigned_turn() {
    assert!(valid_turn_metadata_target(Some((6, None)), 6));
    assert!(!valid_turn_metadata_target(Some((6, Some(7))), 6));
    assert!(!valid_turn_metadata_target(Some((5, None)), 6));
    assert!(!valid_turn_metadata_target(None, 6));
}

#[test]
fn indexed_gap_keeps_first_position_and_exact_checked_total() {
    use GapProjection::{Add, Idle, InvalidSource, Overflow};

    for (native, active, frames, expected) in [
        (None, Some((None, 0)), 2, InvalidSource),
        (Some(1), Some((None, 0)), 0, InvalidSource),
        (Some(1), None, 2, Idle),
        (Some(1), Some((None, 0)), 2, Add { first: 8, lost: 2 }),
        (Some(1), Some((Some(6), 3)), 2, Add { first: 6, lost: 5 }),
        (
            Some(1),
            Some((Some(6), u64::MAX - 1)),
            1,
            Add {
                first: 6,
                lost: u64::MAX,
            },
        ),
        (Some(1), Some((None, u64::MAX)), 1, Overflow { first: 8 }),
        (Some(1), Some((Some(6), u64::MAX)), 1, Overflow { first: 6 }),
    ] {
        assert_eq!(plan_gap_projection(native, active, 8, frames), expected);
    }
}

#[test]
fn indexed_metadata_uses_entry_and_scalar_limits() {
    assert!(!valid_metadata_count(0));
    assert!(valid_metadata_count(1));
    assert!(valid_metadata_count(16));
    assert!(!valid_metadata_count(17));
    assert!(valid_metadata_pair("", ""));
    assert!(valid_metadata_pair(&"界".repeat(64), &"é".repeat(512)));
    assert!(!valid_metadata_pair(&"界".repeat(65), ""));
    assert!(!valid_metadata_pair("", &"é".repeat(513)));
}

#[test]
fn retained_native_id_requires_nonblank_text_at_its_utf8_limit() {
    assert!(valid_retained_native_id(" native "));
    assert!(valid_retained_native_id(&"é".repeat(256)));
    assert!(!valid_retained_native_id(&format!("{}a", "é".repeat(256))));
    assert!(!valid_retained_native_id("\u{2003} \t"));
    assert!(!valid_retained_native_id(""));
}

#[test]
fn observed_rows_require_a_parsed_source_stamp() {
    assert!(valid_observed_source("agt", "agt", 4, 5, true));
    assert!(!valid_observed_source("agt", "agt", 4, 5, false));
    assert!(!valid_observed_source("agt", "other", 4, 5, true));
    assert!(!valid_observed_source("agt", "agt", 4, 6, true));
}

#[test]
fn agent_messages_need_owner_input_and_keep_the_first_position() {
    let plan = |active, content| plan_agent_message_projection(active, 9, content);
    assert_eq!(plan(None, "answer"), None);
    assert_eq!(plan(Some((3, None, Some(6))), "answer"), None);
    let first = AgentMessageProjection {
        turn: 3,
        sequence: 9,
        first_assistant: 9,
        nonempty: true,
    };
    assert_eq!(plan(Some((3, Some(4), None)), "answer"), Some(first));
    let later = AgentMessageProjection {
        first_assistant: 6,
        nonempty: false,
        ..first
    };
    assert_eq!(plan(Some((3, Some(4), Some(6))), " \u{2003}"), Some(later));
}

#[test]
fn response_evidence_keeps_the_original_fields() {
    use ResponseEvidenceEffect as Effect;
    use ResponseEvidenceEvent as Event;
    let previous = PrewriteEvidence {
        operation: 4,
        source: 8,
        stamp: "stamp",
    };
    let plan = |end, event| plan_response_evidence(5, end, event, 9, "stamp", Some(previous));
    let usage = |input, output| Event::Usage { input, output };
    let named = |turn| Event::TurnUsage {
        turn,
        input: 2,
        output: 3,
    };

    assert!(matches!(
        plan(None, Event::Approval),
        Effect::Approval { sequence: 9 }
    ));
    assert!(matches!(plan(Some(7), Event::Approval), Effect::Unchanged));
    for (end, event) in [
        (None, usage(2, 3)),
        (Some(7), usage(2, 3)),
        (Some(7), named(Some(5))),
    ] {
        assert!(matches!(
            plan(end, event),
            Effect::Usage {
                turn: 5,
                sequence: 9,
                input: 2,
                output: 3
            }
        ));
    }
    assert!(matches!(plan(None, named(Some(6))), Effect::Unchanged));
    assert!(matches!(plan(None, named(None)), Effect::Unchanged));
    assert!(matches!(
        plan(None, Event::PrewriteFailure(4)),
        Effect::RememberPrewrite(PrewriteEvidence {
            operation: 4,
            source: 9,
            stamp: "stamp"
        })
    ));
    assert!(matches!(
        plan(Some(7), Event::PrewriteFailure(4)),
        Effect::Unchanged
    ));
    assert!(matches!(
        plan(None, Event::PrewriteFailure(5)),
        Effect::Unchanged
    ));
    assert!(matches!(
        plan(None, Event::TurnFailed(5)),
        Effect::AttachPrewrite(Some(8))
    ));
    assert!(matches!(
        plan(None, Event::TurnFailed(6)),
        Effect::Unchanged
    ));
    assert!(matches!(plan(None, Event::Other), Effect::Unchanged));
}

#[test]
fn a_queued_origin_is_consumed_before_its_message_is_recorded() {
    use QueuedOriginEffect::{ConsumeReference, RecordOwnerMessage};
    assert_eq!(plan_queued_origin_effects(None, 9), None);
    assert_eq!(
        plan_queued_origin_effects(Some(4), 9),
        Some([
            ConsumeReference {
                sequence: 4,
                turn: 9
            },
            RecordOwnerMessage {
                sequence: 4,
                turn: 9
            },
        ])
    );
}

const FINISHED: TurnFactPositions = TurnFactPositions {
    turn: 3,
    through: 8,
    generation: 2,
    usage_turn: Some(3),
    usage: Some(7),
    previous: Some(1),
    owner: Some(2),
    first_assistant: Some(5),
    last_message: Some((5, true)),
    metadata: Some(4),
    terminal: Some(6),
    first_gap: None,
    lost_frames: 0,
    source_completed: true,
    outcome: TurnFactOutcome::Completed,
};

#[test]
fn turn_facts_refuse_response_evidence_first() {
    use TurnFactValidation::{ResponseOutOfInterval, TurnOutOfInterval, Valid};
    let evidence = TurnFactEvidence {
        positions: FINISHED,
        response_usage_turn: Some(3),
        response_usage_sequence: Some(8),
        approval_change_sequence: Some(5),
        prewrite_failure_sequence: None,
        conversation_id: "native",
        model: Some("model"),
        start_dated: true,
    };
    assert_eq!(validate_turn_fact_evidence(evidence), Valid);
    let malformed = TurnFactEvidence {
        start_dated: false,
        ..evidence
    };
    assert_eq!(validate_turn_fact_evidence(malformed), TurnOutOfInterval);
    for late in [
        TurnFactEvidence {
            approval_change_sequence: Some(6),
            ..malformed
        },
        TurnFactEvidence {
            response_usage_turn: Some(2),
            ..malformed
        },
        TurnFactEvidence {
            response_usage_sequence: None,
            ..malformed
        },
        TurnFactEvidence {
            prewrite_failure_sequence: Some(5),
            ..malformed
        },
    ] {
        assert_eq!(validate_turn_fact_evidence(late), ResponseOutOfInterval);
    }
    let failed = TurnFactPositions {
        outcome: TurnFactOutcome::Failed,
        source_completed: false,
        ..FINISHED
    };
    assert!(valid_response_fact_positions(ResponseFactPositions {
        turn: 3,
        through: 8,
        usage_turn: None,
        usage: None,
        approval: None,
        prewrite: Some(5),
        terminal: Some(6),
        failed: true,
    }));
    assert_eq!(
        validate_turn_fact_evidence(TurnFactEvidence {
            positions: failed,
            prewrite_failure_sequence: Some(5),
            ..evidence
        }),
        Valid
    );
    for refused in [
        TurnFactEvidence {
            conversation_id: " ",
            ..evidence
        },
        TurnFactEvidence {
            model: Some(" model"),
            ..evidence
        },
    ] {
        assert_eq!(validate_turn_fact_evidence(refused), TurnOutOfInterval);
    }
    assert_eq!(final_turn_answer(true, 0, Some((5, true, true))), Some(5));
    for (completed, lost, last) in [
        (false, 0, Some((5, true, true))),
        (true, 1, Some((5, true, true))),
        (true, 0, Some((5, false, true))),
        (true, 0, Some((5, true, false))),
        (true, 0, None),
    ] {
        assert_eq!(final_turn_answer(completed, lost, last), None);
    }
}

#[test]
fn turn_positions_stay_inside_their_source_interval() {
    assert!(valid_turn_fact_positions(FINISHED));
    let active = TurnFactPositions {
        outcome: TurnFactOutcome::Active,
        source_completed: false,
        terminal: None,
        ..FINISHED
    };
    let gapped = TurnFactPositions {
        outcome: TurnFactOutcome::Interrupted,
        source_completed: false,
        first_gap: Some(4),
        lost_frames: 1,
        ..FINISHED
    };
    assert!(valid_turn_fact_positions(active));
    assert!(valid_turn_fact_positions(gapped));
    type Change = fn(TurnFactPositions) -> TurnFactPositions;
    let changes: [Change; 16] = [
        |facts| TurnFactPositions { turn: 0, ..facts },
        |facts| TurnFactPositions { turn: 9, ..facts },
        |facts| TurnFactPositions {
            generation: 0,
            ..facts
        },
        |facts| TurnFactPositions {
            usage: None,
            ..facts
        },
        |facts| TurnFactPositions {
            usage: Some(9),
            ..facts
        },
        |facts| TurnFactPositions {
            previous: Some(3),
            ..facts
        },
        |facts| TurnFactPositions {
            owner: None,
            ..facts
        },
        |facts| TurnFactPositions {
            owner: Some(3),
            ..facts
        },
        |facts| TurnFactPositions {
            first_assistant: Some(3),
            ..facts
        },
        |facts| TurnFactPositions {
            metadata: Some(9),
            ..facts
        },
        |facts| TurnFactPositions {
            last_message: None,
            ..facts
        },
        |facts| TurnFactPositions {
            last_message: Some((3, true)),
            ..facts
        },
        |facts| TurnFactPositions {
            terminal: Some(5),
            ..facts
        },
        |facts| TurnFactPositions {
            terminal: None,
            ..facts
        },
        |facts| TurnFactPositions {
            source_completed: false,
            ..facts
        },
        |facts| TurnFactPositions {
            lost_frames: 1,
            first_gap: Some(4),
            ..facts
        },
    ];
    for change in changes {
        assert!(!valid_turn_fact_positions(change(FINISHED)));
    }
    let late_gap = TurnFactPositions {
        first_gap: Some(6),
        ..gapped
    };
    assert!(!valid_turn_fact_positions(late_gap));
}
