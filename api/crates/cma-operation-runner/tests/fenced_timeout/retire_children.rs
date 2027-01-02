use cma_operation_runner::fenced_timeout::retire_children_rules::*;
use cma_sandbox_domain::status::AgentStatus;

#[test]
fn prefetch_and_page_boundaries_keep_exact_rows() {
    assert_eq!(retire_agents_input::<u8>(None, 2), RetiredAgentInput::Read);
    assert_eq!(
        retire_agents_input(Some(Vec::<u8>::new()), 2),
        RetiredAgentInput::Empty
    );
    assert_eq!(
        retire_agents_input(Some(vec![7]), 2),
        RetiredAgentInput::Deferred(vec![7])
    );
    assert_eq!(
        retire_agents_input(Some(vec![8, 6]), 2),
        RetiredAgentInput::Page(vec![8, 6])
    );
    assert_eq!(retire_agents_page(2, 2, 0), RetiredAgentPage::ReadAgain);
    assert_eq!(retire_agents_page(0, 2, 0), RetiredAgentPage::FinishedEmpty);
    assert_eq!(
        retire_agents_page(0, 2, 3),
        RetiredAgentPage::FinishedWithAgents
    );
}

#[test]
fn retirement_uses_original_format_and_ordered_page_writes() {
    assert_eq!(
        retire_agents_format::<u8, u8>(Ok(None)),
        Ok(RetiredAgentFormat::Legacy)
    );
    assert_eq!(
        retire_agents_format::<u8, u8>(Ok(Some(9))),
        Ok(RetiredAgentFormat::Segmented(9))
    );
    assert_eq!(retire_agents_format::<u8, u8>(Err(7)), Err(7));
    assert_eq!(
        retire_agent_close::<u8, u8>(AgentCloseResult::None),
        (None, vec![])
    );
    assert_eq!(
        retire_agent_close::<u8, u8>(AgentCloseResult::Deferred(8)),
        (Some(8), vec![])
    );
    assert_eq!(
        retire_agent_close::<u8, u8>(AgentCloseResult::Paged(vec![17, 8])),
        (None, vec![17, 8])
    );
    assert_eq!(
        retire_agent_step(Some((7u8, true)), Some(2u8), 3),
        RetiredAgentStep::ExecuteSegmented(7, Some(2))
    );
    assert_eq!(
        retire_agent_step(Some((7u8, false)), Some(2u8), 3),
        RetiredAgentStep::WriteLegacy(2)
    );
    assert_eq!(
        retire_agent_step::<u8, u8>(None, None, 3),
        RetiredAgentStep::Settle
    );
    assert_eq!(
        retire_agent_step::<u8, u8>(None, None, 0),
        RetiredAgentStep::FinishPage
    );
}

#[test]
fn terminal_history_preserves_all_events_and_first_error() {
    use AgentRetirementEvent::*;
    let before = AgentRetirementPreimage {
        status: AgentStatus::Working,
        turn: Some(7),
        last_sequence: 13,
        work_fence: 9,
        held_fence: Some(12),
        operation_fence: 8,
        revision: 4,
        at: "time",
    };
    let operation = || Ok::<_, u8>(Some(3u8));
    let first = || Ok::<_, u8>(Some(4u8));
    let after = retire_terminal_agent(before, operation, first).unwrap();
    assert_eq!(
        after.events,
        [
            TurnInterrupted(7),
            Operation(3),
            FirstMessage(4),
            StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Deleted
            },
            Deleted
        ]
    );
    assert_eq!(
        (after.first_sequence, after.last_sequence, after.work_fence),
        (14, 18, 13)
    );
    assert_eq!(
        (
            after.status,
            after.operation_fence,
            after.revision,
            after.at
        ),
        (AgentStatus::Deleted, 9, 5, "time")
    );

    assert_eq!(
        retire_terminal_agent(
            AgentRetirementPreimage {
                last_sequence: u64::MAX,
                revision: u64::MAX,
                ..before
            },
            operation,
            first
        ),
        Err(AgentRetirementRefusal::SequenceConflict)
    );
    assert_eq!(
        retire_terminal_agent(
            AgentRetirementPreimage {
                held_fence: Some(u64::MAX),
                ..before
            },
            operation,
            first
        ),
        Err(AgentRetirementRefusal::Conflict)
    );
    assert_eq!(
        retire_terminal_agent(
            AgentRetirementPreimage {
                last_sequence: u64::MAX,
                ..before
            },
            || Err::<Option<u8>, _>(33),
            || -> Result<Option<u8>, _> { panic!("operation refused first") }
        ),
        Err(AgentRetirementRefusal::Conversation(33))
    );
}
