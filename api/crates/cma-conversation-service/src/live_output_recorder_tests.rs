use super::{AgentConversationError, OutputStoreAction, project_store_action};

#[test]
fn store_action_retains_every_raw_result() {
    let ok = Ok(17u64);
    assert_eq!(project_store_action(&ok), OutputStoreAction::Use(&17));

    let unavailable = Err::<u64, _>(AgentConversationError::Unavailable(
        "retry detail 29".into(),
    ));
    assert_eq!(
        project_store_action(&unavailable),
        OutputStoreAction::Retry("retry detail 29"),
    );

    for error in [
        AgentConversationError::NotFound,
        AgentConversationError::StaleGeneration,
        AgentConversationError::InvalidState("invalid state 31"),
        AgentConversationError::Corrupt("corrupt detail 37".into()),
        AgentConversationError::ReopenOutputDiscontinuity,
        AgentConversationError::CapacityExceeded,
    ] {
        let result = Err::<u64, _>(error.clone());
        assert_eq!(
            project_store_action(&result),
            OutputStoreAction::Refuse(&error)
        );
    }
}
