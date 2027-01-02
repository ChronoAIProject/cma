use crate::queued_input_rules::queued_edit_rule;

verus! {

pub open spec fn queued_command_tag_rule<C, M>(
    command: &AgentCommand<C, M>, tag: QueuedInputCommand,
) -> bool {
    &&& (command is Message) <==> (tag is Message)
    &&& (command is Steer) <==> (tag is Steer)
    &&& (command is Interrupt) <==> (tag is Interrupt)
    &&& (command is AnswerApproval) <==> (tag is AnswerApproval)
}

pub open spec fn queued_status_tag_rule(status: AgentResponseStatus, tag: QueuedInputStatus) -> bool {
    &&& (status is Queued) <==> (tag is Queued)
    &&& (status is InProgress) <==> (tag is InProgress)
    &&& (status is WaitingAction) <==> (tag is WaitingAction)
    &&& (status is Completed) <==> (tag is Completed)
    &&& (status is Failed) <==> (tag is Failed)
    &&& (status is Cancelled) <==> (tag is Cancelled)
}

pub open spec fn retained_edit_header(
    edit: RetainedEdit, source_id: &AgentCommandId, source_revision: u64,
) -> bool {
    &&& edit.schema_version == 1
    &&& edit.command_id.0@ == source_id.0@
    &&& 2 <= edit.command_revision <= source_revision
}

pub open spec fn retained_edit_allowed(input: QueuedInput) -> bool {
    exists|allowed: bool| queued_edit_rule(input, allowed) && allowed
}

#[verifier::prophetic]
pub open spec fn retained_edit_eligible<'a, F: FnOnce() -> QueuedInput<'a>>(
    edit: RetainedEdit<'a>, source_id: &AgentCommandId, source_revision: u64, facts: F,
) -> bool {
    &&& retained_edit_header(edit, source_id, source_revision)
    &&& exists|input: QueuedInput<'a>| #[trigger] facts.ensures((), input) && retained_edit_allowed(input)
}

#[verifier::prophetic]
pub open spec fn retained_edit_answers<'a, T, F: FnOnce() -> QueuedInput<'a>, V: FnOnce(&'a str) -> Result<T, ()>>(
    edit: RetainedEdit<'a>, source_id: &AgentCommandId, source_revision: u64,
    facts: F, canonical: V,
) -> bool {
    &&& retained_edit_header(edit, source_id, source_revision) ==> {
        &&& facts.requires(())
        &&& exists|input: QueuedInput<'a>| #[trigger] facts.ensures((), input)
        &&& forall|first: QueuedInput<'a>, second: QueuedInput<'a>|
            #[trigger] facts.ensures((), first) && #[trigger] facts.ensures((), second)
                ==> first == second
    }
    &&& retained_edit_eligible(edit, source_id, source_revision, facts) ==> {
        &&& canonical.requires((edit.text,))
        &&& exists|answer: Result<T, ()>| #[trigger] canonical.ensures((edit.text,), answer)
        &&& forall|first: Result<T, ()>, second: Result<T, ()>|
            #[trigger] canonical.ensures((edit.text,), first)
                && #[trigger] canonical.ensures((edit.text,), second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn retained_edit_rule<'a, T, F: FnOnce() -> QueuedInput<'a>, V: FnOnce(&'a str) -> Result<T, ()>>(
    edit: RetainedEdit<'a>, source_id: &AgentCommandId, source_revision: u64,
    facts: F, canonical: V, result: Result<T, ()>,
) -> bool {
    if retained_edit_eligible(edit, source_id, source_revision, facts) {
        canonical.ensures((edit.text,), result)
    } else {
        result == Err(())
    }
}

#[verifier::prophetic]
pub open spec fn retained_message_content<'a, C, F: FnOnce() -> QueuedInput<'a>, V: FnOnce(&'a str) -> Result<Vec<AgentContent<C>>, ()>>(
    edit: RetainedEdit<'a>, source_id: &AgentCommandId, source_revision: u64, facts: F, canonical: V,
) -> bool {
    retained_edit_eligible(edit, source_id, source_revision, facts) ==>
        forall|answer: Result<Vec<AgentContent<C>>, ()>| #[trigger] canonical.ensures((edit.text,), answer)
            && answer is Ok ==> {
                &&& answer->Ok_0@.len() == 1
                &&& answer->Ok_0@[0] matches AgentContent::Text { text }
                &&& text@ == edit.text@
            }
}

#[verifier::prophetic]
pub open spec fn effective_queued_command_rule<'a, C, M, F: FnOnce() -> QueuedInput<'a>, V: FnOnce(&'a str) -> Result<Vec<AgentContent<C>>, ()>>(
    command: &AgentCommand<C, M>, edit: Option<RetainedEdit<'a>>,
    source_id: &AgentCommandId, source_revision: u64, facts: F, canonical: V,
    result: Result<AgentCommand<C, M>, ()>,
) -> bool {
    match edit {
        None => result == Ok(*command),
        Some(change) => {
            if !retained_edit_eligible(change, source_id, source_revision, facts) {
                result == Err(())
            } else {
                exists|answer: Result<Vec<AgentContent<C>>, ()>| #[trigger] canonical.ensures((change.text,), answer)
                    && match (answer, *command) {
                        (Ok(content), AgentCommand::Message { input, order, metadata }) => {
                            &&& result matches Ok(AgentCommand::Message {
                                input: updated, order: retained_order, metadata: retained_metadata,
                            })
                            &&& retained_order == order
                            &&& retained_metadata == metadata
                            &&& updated.task_acceptance == input.task_acceptance
                            &&& updated.content == content
                            &&& updated.content@.len() == 1
                            &&& updated.content@[0] matches AgentContent::Text { text }
                            &&& text@ == change.text@
                        },
                        _ => result == Err(()),
                    }
            }
        },
    }
}

}
