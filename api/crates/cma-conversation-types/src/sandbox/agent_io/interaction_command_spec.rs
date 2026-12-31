use super::interaction_input::{earliest_input_event, first_input_event_mut_rule, input_text_rule};

verus! {

pub open spec fn command_message_rule<C, M>(text: &String, metadata: &M, result: &AgentCommand<C, M>) -> bool {
    &&& *result matches AgentCommand::Message { input, order, metadata: carried }
    &&& input_text_rule(text, &input)
    &&& order is Append
    &&& carried == *metadata
}

pub open spec fn command_kind_rule<C, M>(command: &AgentCommand<C, M>, result: AgentOperationKind) -> bool {
    &&& (result is SendMessage) <==> (command is Message)
    &&& (result is Steer) <==> (command is Steer)
    &&& (result is Interrupt) <==> (command is Interrupt)
    &&& (result is AnswerApproval) <==> (command is AnswerApproval)
}

pub open spec fn command_task_rule<C, M>(command: &AgentCommand<C, M>, result: Option<&TaskAcceptanceIntent>) -> bool {
    match *command {
        AgentCommand::Message { input, .. } => match result {
            None => input.task_acceptance is None,
            Some(task) => input.task_acceptance == Some(*task),
        },
        _ => result is None,
    }
}

pub open spec fn command_event_rule<C, M>(command: &AgentCommand<C, M>, result: Option<&C>) -> bool {
    &&& (*command matches AgentCommand::Message { input, .. } ==> earliest_input_event(&input, result))
    &&& (*command matches AgentCommand::Steer { input } ==> earliest_input_event(&input, result))
    &&& (!(command is Message || command is Steer) ==> result is None)
}

#[verifier::prophetic]
pub open spec fn command_event_mut_rule<C, M>(
    before: &AgentCommand<C, M>, after: &AgentCommand<C, M>, result: Option<&mut C>,
) -> bool {
    match *before {
        AgentCommand::Message { input, order, metadata } =>
            *after matches AgentCommand::Message { input: updated, order: retained_order, metadata: retained_metadata }
            && retained_order == order
            && retained_metadata == metadata
            && first_input_event_mut_rule(&input, &updated, result),
        AgentCommand::Steer { input } =>
            *after matches AgentCommand::Steer { input: updated }
            && first_input_event_mut_rule(&input, &updated, result),
        _ => result is None && *after == *before,
    }
}

}
