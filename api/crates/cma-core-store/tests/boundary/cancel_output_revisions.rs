use cma_core_store::cancel_output_revisions::rules::{
    confirms_execution, consecutive_batch, flushed_message, interrupt_alone, interrupt_position,
    output_only, presented_anchor, presented_event, presented_run, prior_mode, progress_floor,
    proof_is_current, stored_count, stored_number, takes_usage, text_floor, text_only, text_range,
    usage_advances, withdrawal, ClaimedInterrupt, CurrentProgress, DeliveryStage,
    InterruptPosition, ModeScope, OutputEvent, PresentedAnchor, PresentedEvent, PresentedRun,
    PriorUsage, ProofIdentity, RebuiltAgent, RetainedOperation, StoredRange, TextRange, TurnTokens,
    UsageCounters, UsageReport, Withdrawal, WithdrawalAnchor, WithdrawalState,
};
use layer2_core::sandbox::{AgentStatus, AgentTurnUsage, AgentUsageCheckpoint};
use mongodb::bson::{doc, Document};

const LARGEST: u64 = i64::MAX as u64;

fn checkpoint(input: u64) -> AgentUsageCheckpoint {
    AgentUsageCheckpoint {
        conversation_id: "conversation".into(),
        input_tokens: input,
        output_tokens: 4,
        current_turn: Some(AgentTurnUsage {
            turn_sequence: 7,
            input_tokens: input,
            output_tokens: 4,
        }),
        ..Default::default()
    }
}

fn counted(stored: &AgentUsageCheckpoint) -> PriorUsage<'_, AgentUsageCheckpoint> {
    PriorUsage {
        counters: UsageCounters {
            input: stored.input_tokens,
            output: stored.output_tokens,
            turn: stored.current_turn.map(|turn| TurnTokens {
                sequence: turn.turn_sequence,
                input: turn.input_tokens,
                output: turn.output_tokens,
            }),
        },
        stored,
    }
}

#[test]
fn a_proof_counts_for_one_exact_agent() {
    let stored = ProofIdentity {
        created_at: Some("2026-12-31T00:00:00Z"),
        generation: Some(2),
        through: Some(9),
    };
    let current = |stored, generation, revision| {
        proof_is_current(stored, "2026-12-31T00:00:00Z", generation, revision)
    };
    assert!(current(stored, Some(2), 9));
    assert!(!proof_is_current(
        stored,
        "2026-12-31T00:00:01Z",
        Some(2),
        9
    ));
    assert!(!current(stored, Some(3), 9) && !current(stored, None, 9));
    assert!(!current(stored, Some(2), 10) && !current(stored, Some(2), 8));
    let unbound = ProofIdentity {
        generation: None,
        ..stored
    };
    assert!(!current(unbound, None, 9));
}

#[test]
fn ranges_belong_to_the_active_turn() {
    let stored = StoredRange {
        from: Some(5),
        turn: Some(7),
    };
    assert_eq!(text_floor(Some(7), 7, stored, 6), Some(5));
    assert_eq!(text_floor(Some(7), 7, stored, 5), None);
    assert_eq!(
        progress_floor(Some(7), 7, stored, 5, Some(3), Some(3)),
        Some(5)
    );
    assert_eq!(
        progress_floor(Some(7), 7, stored, 4, Some(3), Some(3)),
        None
    );
    for (bound, current) in [(Some(3), Some(4)), (None, None), (Some(3), None)] {
        assert_eq!(progress_floor(Some(7), 7, stored, 9, bound, current), None);
    }
    for (active, turn) in [(Some(8), 8), (Some(7), 8), (None, 7)] {
        assert_eq!(text_floor(active, turn, stored, 9), None);
        assert_eq!(
            progress_floor(active, turn, stored, 9, Some(3), Some(3)),
            None
        );
    }
    let zero = StoredRange {
        from: Some(0),
        ..stored
    };
    assert_eq!(text_floor(Some(7), 7, zero, 9), None);
}

#[test]
fn a_batch_moves_both_counters() {
    assert!(consecutive_batch(2, 4, 5, 10, 12));
    for (entries, next_revision, next_last_seq) in [(0, 5, 10), (2, 6, 12), (2, 5, 13), (2, 4, 12)]
    {
        assert!(!consecutive_batch(
            entries,
            4,
            next_revision,
            10,
            next_last_seq
        ));
    }
    assert!(!consecutive_batch(1, u64::MAX, 0, 10, 11));
    assert!(!consecutive_batch(1, 4, 5, u64::MAX, 0));
}

#[test]
fn output_confirms_only_its_own_message() {
    let sent = RetainedOperation {
        sequence: 6,
        turn: 7,
        generation: 2,
        message: true,
        stage: DeliveryStage::DispatchFenced,
    };
    let written = RetainedOperation {
        stage: DeliveryStage::WriteConfirmed,
        ..sent
    };
    assert!(confirms_execution(sent, 6, Some(7), Some(2)));
    assert!(confirms_execution(written, 6, Some(7), Some(2)));
    let done = RetainedOperation {
        stage: DeliveryStage::Other,
        ..sent
    };
    let control = RetainedOperation {
        message: false,
        ..sent
    };
    assert!(!confirms_execution(done, 6, Some(7), Some(2)));
    assert!(!confirms_execution(control, 6, Some(7), Some(2)));
    for (reported, turn, generation) in [
        (5, Some(7), Some(2)),
        (6, Some(8), Some(2)),
        (6, None, Some(2)),
        (6, Some(7), Some(3)),
        (6, Some(7), None),
    ] {
        assert!(!confirms_execution(sent, reported, turn, generation));
    }
}

#[test]
fn stored_numbers_keep_their_value() {
    assert_eq!(stored_number(LARGEST), Some(i64::MAX));
    assert_eq!(stored_number(LARGEST + 1), None);
    assert_eq!(stored_count(Some(0)), Some(0));
    assert_eq!(stored_count(Some(i64::MAX)), Some(LARGEST));
    assert_eq!(stored_count(Some(-1)), None);
    assert_eq!(stored_count(None), None);
}

#[test]
fn output_leaves_the_rest_of_the_agent_alone() {
    let same = |left: &Document, right: &Document| left == right;
    let agent = doc! {"revision": 5_i64, "status": "working"};
    let changed = doc! {"revision": 5_i64, "status": "ready"};
    let event = doc! {"input": 3_i64};
    let only = |published, derived, reported| {
        output_only(
            &RebuiltAgent {
                rebuilt: &agent,
                published,
            },
            Some(UsageReport { derived, reported }),
            same,
            same,
        )
    };
    let plain = |published| {
        let agent = RebuiltAgent {
            rebuilt: &agent,
            published,
        };
        output_only(&agent, None::<UsageReport<'_, Document>>, same, same)
    };
    assert!(plain(&agent) && !plain(&changed));
    assert!(only(&agent, Some(&event), &event));
    assert!(!only(&changed, Some(&event), &event));
    assert!(!only(&agent, Some(&agent), &event));
    assert!(!only(&agent, None, &event));
}

#[test]
fn usage_only_grows() {
    let same = |left: &AgentUsageCheckpoint, right: &AgentUsageCheckpoint| left == right;
    let advances = |new: &AgentUsageCheckpoint, old: Option<&AgentUsageCheckpoint>| {
        usage_advances(
            &counted(new),
            &new.conversation_id,
            old.map(counted),
            Some(7),
            Some("conversation"),
            same,
        )
    };
    let (old, new) = (checkpoint(3), checkpoint(5));
    assert!(advances(&new, None) && advances(&new, Some(&old)));
    assert!(!advances(&new, Some(&new)), "an unchanged report");
    assert!(!advances(&old, Some(&new)), "a falling counter");
    // Equal counters with another source are a new report.
    let mut source = new.clone();
    source.source_turn = "second".into();
    assert!(advances(&source, Some(&new)));
    // Only the counters of the same turn may not fall.
    let mut turn = new.clone();
    turn.current_turn.as_mut().unwrap().input_tokens = 9;
    assert!(!advances(&source, Some(&turn)));
    turn.current_turn.as_mut().unwrap().turn_sequence = 6;
    assert!(advances(&source, Some(&turn)));
    for (active, conversation) in [
        (Some(8), Some("conversation")),
        (None, Some("conversation")),
        (Some(7), Some("other")),
        (Some(7), None),
    ] {
        assert!(!usage_advances(
            &counted(&new),
            &new.conversation_id,
            None,
            active,
            conversation,
            same
        ));
    }
}

#[test]
fn a_mode_belongs_to_one_runtime() {
    let same = |left: &Option<Document>, right: &Option<Document>| left == right;
    let (none, set) = (None, Some(doc! {"model": "other"}));
    let before = || ModeScope {
        generation: Some(2),
        conversation: Some("conversation"),
        settings: &none,
    };
    assert_eq!(
        prior_mode(Some("mode"), &before(), &before(), same),
        Some("mode")
    );
    assert_eq!(prior_mode(None, &before(), &before(), same), None);
    for after in [
        ModeScope {
            generation: Some(3),
            ..before()
        },
        ModeScope {
            generation: None,
            ..before()
        },
        ModeScope {
            conversation: None,
            ..before()
        },
        ModeScope {
            conversation: Some("other"),
            ..before()
        },
        ModeScope {
            settings: &set,
            ..before()
        },
    ] {
        assert_eq!(prior_mode(Some("mode"), &before(), &after, same), None);
    }
}

#[test]
fn each_log_entry_has_its_own_output_event() {
    use layer2_core::sandbox::AgentLogKind;

    // The text is that of the sample. Every other entry is unlisted.
    super::agent_log_events::assert_names(
        |event| {
            let digest = matches!(event, AgentLogKind::ModeChanged { .. }).then_some("digest");
            format!("{:?}", OutputEvent::from((event, digest)))
        },
        &[
            ("ModeChanged", "ModeChanged(\"digest\")"),
            ("UsageUpdated", "UsageUpdated"),
            ("AgentMessageDelta", "AgentMessageDelta(5)"),
            ("ToolCallStarted", "ToolCallStarted"),
            ("ToolCallUpdated", "ToolCallUpdated"),
            ("ToolOutputReported", "ToolOutputReported"),
            ("ToolExitCodeReported", "ToolExitCodeReported"),
            ("AgentMessage", "AgentMessage"),
            ("TurnStarted", "TurnStarted"),
            ("OwnerMessage", "OwnerMessage"),
            ("TurnCompleted", "TurnCompleted"),
            ("TurnInterrupted", "TurnInterrupted"),
            ("StatusChanged", "StatusChanged"),
            ("OperationDeliveryChanged", "OperationDeliveryChanged"),
            ("FirstMessageChanged", "FirstMessageChanged"),
            ("Usage", "Usage"),
        ],
        "Unlisted",
    );
}

#[test]
fn every_event_has_one_effect() {
    use OutputEvent::*;
    assert_eq!(
        presented_event(ModeChanged("digest")),
        PresentedEvent::Mode("digest")
    );
    assert_eq!(
        presented_event(AgentMessageDelta(0)),
        PresentedEvent::Text { empty: true }
    );
    assert_eq!(
        presented_event(AgentMessageDelta(1)),
        PresentedEvent::Text { empty: false }
    );
    assert_eq!(presented_event(UsageUpdated), PresentedEvent::Usage);
    assert_eq!(presented_event(AgentMessage), PresentedEvent::Message);
    assert_eq!(presented_event(Unlisted), PresentedEvent::Other);
    for tool in [
        ToolCallStarted,
        ToolCallUpdated,
        ToolOutputReported,
        ToolExitCodeReported,
    ] {
        assert_eq!(presented_event(tool), PresentedEvent::Tool);
    }
    for boundary in [
        TurnStarted,
        OwnerMessage,
        TurnCompleted,
        TurnInterrupted,
        StatusChanged,
        OperationDeliveryChanged,
        FirstMessageChanged,
        Usage,
    ] {
        assert_eq!(presented_event(boundary), PresentedEvent::Boundary);
    }
}

#[test]
fn progress_continues_or_ends_a_range() {
    use PresentedEvent::*;
    let text = Text { empty: false };
    assert!(flushed_message(&[Message, Tool]));
    for events in [&[Message][..], &[Message, Tool, text], &[Tool, Message]] {
        assert!(!flushed_message(events));
    }
    let after = |events: &[PresentedEvent<'static>]| {
        let run = presented_run(Some("one"), true, events);
        (run.extends, run.mode)
    };
    for events in [
        &[Tool, text][..],
        &[Usage],
        &[Mode("one")],
        &[Message, Tool],
        &[],
    ] {
        assert_eq!(after(events), (true, Some("one")), "{events:?}");
    }
    for events in [&[Message][..], &[Usage, Tool], &[Tool, Boundary]] {
        assert_eq!(after(events), (false, Some("one")), "{events:?}");
    }
    assert_eq!(after(&[Mode("two"), Tool]), (false, Some("two")));
    assert_eq!(after(&[Other]), (false, None));
    assert_eq!(after(&[Text { empty: true }]), (false, None));
    assert!(!presented_run(Some("one"), false, &[Tool]).extends);
    assert!(!presented_run(None, true, &[Mode("one")]).extends);
}

#[test]
fn a_range_keeps_its_start_only_when_continued() {
    let continued = PresentedRun {
        extends: true,
        mode: Some("mode"),
    };
    let ended = PresentedRun {
        extends: false,
        mode: None,
    };
    let from = |run, turn, floor| {
        presented_anchor(run, turn, floor, 9, Some(2), Some(3)).map(|anchor| {
            let PresentedAnchor {
                from,
                generation,
                fence,
            } = anchor;
            assert_eq!((generation, fence), (2, 3));
            from
        })
    };
    assert_eq!(from(continued, Some(7), Some(5)), Some(5));
    assert_eq!(from(continued, Some(7), None), Some(9));
    assert_eq!(from(ended, Some(7), Some(5)), Some(9));
    assert_eq!(from(continued, None, Some(5)), Some(9));
    assert_eq!(from(ended, None, None), None);
    for (generation, fence) in [(None, Some(3)), (Some(2), None)] {
        assert_eq!(
            presented_anchor(continued, Some(7), Some(5), 9, generation, fence),
            None
        );
    }
}

#[test]
fn only_text_grows_the_text_range() {
    let text = PresentedEvent::Text { empty: false };
    assert!(text_only(true, &[text, text]) && text_only(true, &[]));
    assert!(!text_only(false, &[text]));
    for other in [
        PresentedEvent::Tool,
        PresentedEvent::Usage,
        PresentedEvent::Text { empty: true },
    ] {
        assert!(!text_only(true, &[text, other]));
    }
}

#[test]
fn a_text_range_ends_at_this_revision() {
    let range = |from| {
        Some(TextRange {
            from,
            through: 5,
            turn: 7,
            generation: 2,
        })
    };
    assert_eq!(text_range(None, 4, 5, Some(7), Some(2)), range(4));
    assert_eq!(text_range(Some(1), 4, 5, Some(7), Some(2)), range(1));
    for (floor, next, turn, generation) in [
        (None, 5, None, Some(2)),
        (None, 5, Some(7), None),
        (Some(LARGEST + 1), 5, Some(7), Some(2)),
        (None, LARGEST + 1, Some(7), Some(2)),
        (None, 5, Some(LARGEST + 1), Some(2)),
        (None, 5, Some(7), Some(LARGEST + 1)),
    ] {
        assert_eq!(text_range(floor, 4, next, turn, generation), None);
    }
}

#[test]
fn a_withdrawal_moves_the_fence() {
    let state = WithdrawalState {
        replay: false,
        floor: Some(5),
        turn: Some(7),
        revision: 9,
        fence: Some(3),
        generation: Some(2),
    };
    let anchor = WithdrawalAnchor {
        revision: 10,
        fence: 4,
        turn: 7,
        generation: 2,
    };
    assert_eq!(withdrawal(state), Withdrawal::Restart(anchor));
    let again = WithdrawalState {
        replay: true,
        ..state
    };
    assert_eq!(withdrawal(again), Withdrawal::FenceAndPresentation);
    let unseen = WithdrawalState {
        floor: None,
        ..again
    };
    assert_eq!(withdrawal(unseen), Withdrawal::Fence);
    let idle = WithdrawalState {
        turn: None,
        fence: None,
        ..state
    };
    assert_eq!(withdrawal(idle), Withdrawal::Fence);
    for refused in [
        WithdrawalState {
            fence: None,
            ..state
        },
        WithdrawalState {
            generation: None,
            ..state
        },
        WithdrawalState {
            revision: LARGEST,
            ..state
        },
        WithdrawalState {
            fence: Some(LARGEST),
            ..state
        },
    ] {
        assert_eq!(withdrawal(refused), Withdrawal::Refused, "{refused:?}");
    }
}

#[test]
fn an_interrupt_follows_proved_progress() {
    let request = ClaimedInterrupt {
        claimed: true,
        guarded: true,
        expected_revision: 5,
        expected_last_seq: 10,
        revision: 6,
        last_seq: 11,
        reported: Some(11),
        interrupts: true,
        sequence: 11,
    };
    let current = CurrentProgress {
        status: AgentStatus::Working,
        revision: 8,
        last_seq: 13,
        text_floor: None,
        progress_floor: Some(5),
    };
    let moved = Some(InterruptPosition {
        sequence: 14,
        revision: 9,
    });
    assert_eq!(interrupt_position(request, current), moved);
    let text = CurrentProgress {
        text_floor: Some(4),
        progress_floor: Some(8),
        ..current
    };
    assert_eq!(interrupt_position(request, text), moved);
    for current in [
        CurrentProgress {
            progress_floor: Some(6),
            ..current
        },
        CurrentProgress {
            progress_floor: None,
            ..current
        },
        CurrentProgress {
            status: AgentStatus::Ready,
            ..current
        },
        CurrentProgress {
            revision: 5,
            ..current
        },
        CurrentProgress {
            last_seq: 10,
            ..current
        },
        CurrentProgress {
            revision: u64::MAX,
            ..current
        },
    ] {
        assert_eq!(interrupt_position(request, current), None, "{current:?}");
    }
    for request in [
        ClaimedInterrupt {
            claimed: false,
            ..request
        },
        ClaimedInterrupt {
            guarded: false,
            ..request
        },
        ClaimedInterrupt {
            interrupts: false,
            ..request
        },
        ClaimedInterrupt {
            reported: None,
            ..request
        },
        ClaimedInterrupt {
            revision: 7,
            ..request
        },
        ClaimedInterrupt {
            last_seq: 12,
            ..request
        },
    ] {
        assert_eq!(interrupt_position(request, current), None, "{request:?}");
    }
}

#[test]
fn an_interrupt_takes_only_presented_usage() {
    assert!(takes_usage(true, Some(5), 5));
    assert!(!takes_usage(true, Some(6), 5) && !takes_usage(true, None, 5));
    assert!(!takes_usage(false, Some(5), 5));
}

#[test]
fn an_interrupt_changes_nothing_else() {
    let same = |left: &Document, right: &Document| left == right;
    let (agent, changed) = (doc! {"title": "one"}, doc! {"title": "two"});
    let alone = |published| {
        let agent = RebuiltAgent {
            rebuilt: &agent,
            published,
        };
        interrupt_alone(&agent, same)
    };
    assert!(alone(&agent) && !alone(&changed));
}

#[test]
fn every_kind_and_state_of_an_operation_keeps_its_meaning() {
    use layer2_core::sandbox::{
        AgentApprovalDecision, AgentOperationDelivery as State, AgentOperationIntent as Intent,
        AgentOperationKind as Kind, AgentOperationRecord, AgentSettings,
    };

    let record = |intent| {
        AgentOperationRecord::new(17, 3, 7, intent, "2026-12-31T00:00:00Z".into()).unwrap()
    };
    let sent = record(Intent::send_message("message"));
    for (state, stage) in [
        (State::DispatchFenced, DeliveryStage::DispatchFenced),
        (State::WriteConfirmed, DeliveryStage::WriteConfirmed),
        (State::ExecutionObserved, DeliveryStage::Other),
        (State::PreWriteFailed, DeliveryStage::Other),
        (State::RecoveryRequired, DeliveryStage::Other),
        (State::RuntimeLost, DeliveryStage::Other),
    ] {
        let mut stored = sent.clone();
        stored.state = state;
        let read = RetainedOperation::from(&stored);
        assert_eq!((read.sequence, read.turn, read.generation), (17, 7, 3));
        assert!(read.message);
        assert_eq!(read.stage, stage, "{state:?}");
    }
    // Every kind of operation; only a sent message is a message.
    let settings: AgentSettings = serde_json::from_value(serde_json::json!({
        "model": "model", "reasoning_effort": "low", "permission_mode": "guarded"
    }))
    .unwrap();
    let refresh = Intent::RefreshContext {
        service_origin: None,
        revision: 1,
        readiness_receipt: "0".repeat(64),
        guidance: "guidance".into(),
        previous_guidance: Vec::new(),
        settings: settings.clone(),
        working_directory: None,
    };
    let update = Intent::UpdateSettings {
        settings,
        previous: None,
    };
    let approval =
        Intent::answer_approval("approval".into(), AgentApprovalDecision::Allow).unwrap();
    for (intent, kind, message) in [
        (Intent::send_message("message"), Kind::SendMessage, true),
        (Intent::steer("steer"), Kind::Steer, false),
        (Intent::Interrupt, Kind::Interrupt, false),
        (approval, Kind::AnswerApproval, false),
        (update, Kind::UpdateSettings, false),
        (refresh, Kind::RefreshContext, false),
    ] {
        assert_eq!(intent.kind(), kind);
        assert_eq!(
            RetainedOperation::from(&record(intent)).message,
            message,
            "{kind:?}"
        );
    }
}
