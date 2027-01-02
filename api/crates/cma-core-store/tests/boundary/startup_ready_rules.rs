use cma_core_store::operation_rules::startup_ready_rules::*;

#[test]
fn ready_publication_writes_in_order_and_stops_at_the_first_refusal() {
    use ReadyPublicationStep as Step;
    use ReadyWriteResult as Write;
    let source = "prepared Agent";
    let state = "ready record";
    let mut facts = ReadyPublication {
        source: None,
        built: None,
        written: None,
        signed_in: false,
        finished: None,
    };
    assert_eq!(startup_ready_publication_step(&facts), Step::ReadSource);
    facts.source = Some(Err(ReadyAnswer::Replayed));
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::ReturnSource(ReadyAnswer::Replayed)
    );
    facts.source = Some(Ok(&source));
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::BuildState(&source)
    );
    facts.built = Some(None);
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::End(ReadyAnswer::Superseded, false)
    );
    facts.built = Some(Some(&state));
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::WriteReady(&state)
    );
    facts.written = Some(Write::StaleFence);
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::End(ReadyAnswer::StaleFence, false)
    );
    facts.written = Some(Write::Superseded);
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::End(ReadyAnswer::Superseded, false)
    );
    facts.written = Some(Write::Applied);
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::EndSignIn(&state)
    );
    facts.signed_in = true;
    assert_eq!(startup_ready_publication_step(&facts), Step::Finish(&state));
    facts.finished = Some(ReadyAnswer::Superseded);
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::End(ReadyAnswer::Superseded, false)
    );
    facts.finished = Some(ReadyAnswer::Committed);
    assert_eq!(
        startup_ready_publication_step(&facts),
        Step::End(ReadyAnswer::Committed, true)
    );
}

#[test]
fn ready_end_requires_the_event_and_original_command_before_lease_end() {
    use FinishStartupStep as Step;
    let command = "first";
    let event = "ready";
    let mut facts = FinishStartup {
        worktree_advanced: false,
        event: None,
        first_command: Some(&command),
        command_released: false,
        lease_ended: None,
    };
    assert_eq!(startup_ready_finish_step(&facts), Step::AdvanceWorktree);
    facts.worktree_advanced = true;
    assert_eq!(startup_ready_finish_step(&facts), Step::AppendEvent);
    facts.event = Some(&event);
    assert_eq!(
        startup_ready_finish_step(&facts),
        Step::ReleaseFirstCommand(&command)
    );
    facts.command_released = true;
    assert_eq!(startup_ready_finish_step(&facts), Step::EndLease(&event));
    facts.lease_ended = Some(ReadyWriteResult::StaleFence);
    assert_eq!(startup_ready_finish_step(&facts), Step::Superseded);
    facts.lease_ended = Some(ReadyWriteResult::Applied);
    assert_eq!(startup_ready_finish_step(&facts), Step::Committed);
    facts.first_command = None;
    facts.command_released = false;
    facts.lease_ended = None;
    assert_eq!(startup_ready_finish_step(&facts), Step::EndLease(&event));
}

#[test]
fn ready_has_two_consecutive_log_positions_or_refuses() {
    assert_eq!(
        startup_ready_log_positions(0),
        Some(ReadyLogPositions {
            conversation_opened: 1,
            status_changed: 2
        })
    );
    assert_eq!(
        startup_ready_log_positions(u64::MAX - 2),
        Some(ReadyLogPositions {
            conversation_opened: u64::MAX - 1,
            status_changed: u64::MAX
        })
    );
    assert_eq!(startup_ready_log_positions(u64::MAX - 1), None);
    assert_eq!(startup_ready_log_positions(u64::MAX), None);
}
