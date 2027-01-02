use cma_conversation_domain::queued_input_rules::{permits_queued_edit, QueuedInput, QueuedInputCommand, QueuedInputStatus};
use cma_conversation_domain::retained_queued_input::*;
use cma_conversation_types::sandbox::agent_io::{
    AgentCommand, AgentContent, AgentInput, AgentInputOrder, AgentResponseStatus,
};
use cma_conversation_types::sandbox::task_acceptance::TaskAcceptanceIntent;
use cma_types::{ids::AgentCommandId, resource_access::ResourceActor};
use vstd::prelude::*;

verus! {

fn check_queued_command_tag<C, M>(command: &AgentCommand<C, M>) {
    let tag = queued_command_tag(command);
    assert((tag is Message <==> command is Message) && (tag is Steer <==> command is Steer) && (tag is Interrupt <==> command is Interrupt) && (tag is AnswerApproval <==> command is AnswerApproval)); // checks queued_command_tag_rule with retained_queued_input_client::check_queued_command_tag in retained_queued_input::retained_command_and_status_tags_use_the_actual_variants
}

fn check_queued_status_tag(status: AgentResponseStatus) {
    let tag = queued_status_tag(status);
    assert((tag is Queued <==> status is Queued) && (tag is InProgress <==> status is InProgress) && (tag is WaitingAction <==> status is WaitingAction) && (tag is Completed <==> status is Completed) && (tag is Failed <==> status is Failed) && (tag is Cancelled <==> status is Cancelled)); // checks queued_status_tag_rule with retained_queued_input_client::check_queued_status_tag in retained_queued_input::retained_command_and_status_tags_use_the_actual_variants
}

fn facts(actor: &ResourceActor) -> (input: QueuedInput<'_>)
    ensures input.actor == actor, input.command is Message,
        !input.launch_grant, !input.external_event, !input.continuation,
{
    QueuedInput {
        actor, command: QueuedInputCommand::Message, status: QueuedInputStatus::InProgress,
        launch_grant: false, continuation: false, external_event: false, dispatched: true,
        observed: false, failed: false, targeted: true, untouched: false,
    }
}

proof fn observed_facts<'a, F: FnOnce() -> QueuedInput<'a>>(facts: F, input: QueuedInput<'a>)
    requires
        facts.requires(()), facts.ensures((), input),
        forall|other: QueuedInput<'a>| #[trigger] facts.ensures((), other) ==> other == input,
    ensures
        exists|value: QueuedInput<'a>| #[trigger] facts.ensures((), value),
        forall|first: QueuedInput<'a>, second: QueuedInput<'a>|
            #[trigger] facts.ensures((), first) && #[trigger] facts.ensures((), second) ==> first == second,
        (exists|value: QueuedInput<'a>| #[trigger] facts.ensures((), value) && retained_edit_allowed(value))
            <==> retained_edit_allowed(input),
{
    assert forall|first: QueuedInput<'a>, second: QueuedInput<'a>|
        #[trigger] facts.ensures((), first) && #[trigger] facts.ensures((), second)
        implies first == second by {}
}

proof fn observed_answer<'a, T, V: FnOnce(&'a str) -> Result<T, ()>>(
    canonical: V, text: &'a str, answer: Result<T, ()>,
)
    requires
        canonical.requires((text,)), canonical.ensures((text,), answer),
        forall|other: Result<T, ()>| #[trigger] canonical.ensures((text,), other) ==> other == answer,
    ensures
        exists|value: Result<T, ()>| #[trigger] canonical.ensures((text,), value),
        forall|first: Result<T, ()>, second: Result<T, ()>|
            #[trigger] canonical.ensures((text,), first) && #[trigger] canonical.ensures((text,), second)
                ==> first == second,
{
    assert forall|first: Result<T, ()>, second: Result<T, ()>|
        #[trigger] canonical.ensures((text,), first) && #[trigger] canonical.ensures((text,), second)
        implies first == second by {}
}

fn check_retained_edit<'a>(
    actor: &'a ResourceActor, id: &'a AgentCommandId, other: &'a AgentCommandId, text: &'a str,
)
    requires actor is Human, id.0@ != other.0@,
{
    let input = facts(actor);
    let eligible = permits_queued_edit(input);
    assert(eligible);
    let edit = RetainedEdit { schema_version: 1, command_id: id, command_revision: 2, text };
    let wrong_id = validate_retained_edit(edit, other, 2,
        || -> (seen: QueuedInput<'a>) requires false { input },
        |_: &'a str| -> (answer: Result<(), ()>) requires false { Err(()) });
    let early = validate_retained_edit(RetainedEdit { command_revision: 1, ..edit }, id, 2,
        || -> (seen: QueuedInput<'a>) requires false { input },
        |_: &'a str| -> (answer: Result<(), ()>) requires false { Err(()) });
    let future = validate_retained_edit(edit, id, 1,
        || -> (seen: QueuedInput<'a>) requires false { input },
        |_: &'a str| -> (answer: Result<(), ()>) requires false { Err(()) });
    let unknown = validate_retained_edit(RetainedEdit { schema_version: 2, ..edit }, id, 2,
        || -> (seen: QueuedInput<'a>) requires false { input },
        |_: &'a str| -> (answer: Result<(), ()>) requires false { Err(()) });
    let excluded = QueuedInput { external_event: true, ..input };
    let observe = || -> (seen: QueuedInput<'a>) ensures seen == excluded { excluded };
    proof {
        observed_facts(observe, excluded);
        assert(!retained_edit_allowed(excluded));
    }
    let forbidden = validate_retained_edit(edit, id, 2, observe,
        |_: &'a str| -> (answer: Result<(), ()>) requires false { Err(()) });
    let observe = || -> (seen: QueuedInput<'a>) ensures seen == input { input };
    let canonical = |given: &'a str| -> (answer: Result<(), ()>) requires given@ == text@, ensures answer == Err(()) { Err(()) };
    proof {
        assert(retained_edit_allowed(input));
        observed_facts(observe, input);
        observed_answer(canonical, text, Err(()));
    }
    let invalid = validate_retained_edit(edit, id, 2, observe, canonical);
    let observe = || -> (seen: QueuedInput<'a>) ensures seen == input { input };
    let canonical = |given: &'a str| -> (answer: Result<(), ()>) requires given@ == text@, ensures answer == Ok(()) { Ok(()) };
    proof {
        observed_facts(observe, input);
        observed_answer(canonical, text, Ok(()));
    }
    let current = validate_retained_edit(edit, id, 2, observe, canonical);
    let observe = || -> (seen: QueuedInput<'a>) ensures seen == input { input };
    let canonical = |given: &'a str| -> (answer: Result<(), ()>) requires given@ == text@, ensures answer == Ok(()) { Ok(()) };
    proof {
        observed_facts(observe, input);
        observed_answer(canonical, text, Ok(()));
    }
    let later = validate_retained_edit(edit, id, 7, observe, canonical);
    assert(wrong_id is Err && early is Err && future is Err && unknown is Err && forbidden is Err && invalid is Err && current is Ok && later is Ok); // checks retained_edit_rule with retained_queued_input_client::check_retained_edit in retained_queued_input::retained_edit_reads_canonical_text_only_after_exact_header_and_actor
}

fn check_effective_queued_command<'a, C, M>(
    actor: &'a ResourceActor, id: &'a AgentCommandId, text: &'a str,
    content: Vec<AgentContent<C>>, replacement: Vec<AgentContent<C>>,
    another_replacement: Vec<AgentContent<C>>, task: TaskAcceptanceIntent, order: AgentInputOrder, metadata: M,
)
    requires
        actor is Api, replacement@.len() == 1,
        replacement@[0] matches AgentContent::Text { text: stored } && stored@ == text@,
        another_replacement@ == replacement@,
{
    let input = facts(actor);
    let eligible = permits_queued_edit(input);
    assert(eligible);
    let edit = RetainedEdit { schema_version: 1, command_id: id, command_revision: 2, text };
    let original = AgentCommand::Message { input: AgentInput { content, task_acceptance: Some(task) }, order, metadata };
    let observe = || -> (seen: QueuedInput<'a>) ensures seen == input { input };
    let canonical = |given: &'a str| -> (answer: Result<Vec<AgentContent<C>>, ()>)
        requires given@ == text@, ensures answer == Ok(replacement) { Ok(replacement) };
    proof {
        assert(retained_edit_allowed(input));
        observed_facts(observe, input);
        observed_answer(canonical, text, Ok(replacement));
        assert(retained_message_content(edit, id, 3, observe, canonical));
    }
    let replaced = effective_queued_command(original, Some(edit), id, 3, observe, canonical);
    let untouched = effective_queued_command::<C, M>(AgentCommand::Interrupt, None, id, 0,
        || -> (seen: QueuedInput<'a>) requires false { input },
        |_: &'a str| -> (answer: Result<Vec<AgentContent<C>>, ()>) requires false { Err(()) });
    let observe = || -> (seen: QueuedInput<'a>) ensures seen == input { input };
    let canonical = |given: &'a str| -> (answer: Result<Vec<AgentContent<C>>, ()>)
        requires given@ == text@, ensures answer == Ok(another_replacement) { Ok(another_replacement) };
    proof {
        observed_facts(observe, input);
        observed_answer(canonical, text, Ok(another_replacement));
        assert(retained_message_content(edit, id, 3, observe, canonical));
    }
    let wrong_tag = effective_queued_command::<C, M>(AgentCommand::Interrupt, Some(edit), id, 3, observe, canonical);
    assert((replaced matches Ok(AgentCommand::Message { input: changed, order: retained, metadata: kept }) && retained == order && kept == metadata && changed.task_acceptance == Some(task) && changed.content == replacement && changed.content@.len() == 1 && (changed.content@[0] matches AgentContent::Text { text: stored } && stored@ == text@)) && untouched == Ok(AgentCommand::Interrupt) && (wrong_tag is Err)); // checks effective_queued_command_rule with retained_queued_input_client::check_effective_queued_command in retained_queued_input::retained_edit_replaces_only_message_content_and_keeps_unedited_commands
}

proof fn retained_edit_results_agree<'a, T, F: FnOnce() -> QueuedInput<'a>, V: FnOnce(&'a str) -> Result<T, ()>>(
    edit: RetainedEdit<'a>, source_id: &AgentCommandId, source_revision: u64,
    facts: F, canonical: V, first: Result<T, ()>, second: Result<T, ()>,
)
    requires
        retained_edit_answers(edit, source_id, source_revision, facts, canonical),
        retained_edit_rule(edit, source_id, source_revision, facts, canonical, first),
        retained_edit_rule(edit, source_id, source_revision, facts, canonical, second),
    ensures first == second,
{
    if retained_edit_eligible(edit, source_id, source_revision, facts) {
        assert(canonical.ensures((edit.text,), first));
        assert(canonical.ensures((edit.text,), second));
    }
}

proof fn effective_queued_command_results_agree<'a, C, M, F: FnOnce() -> QueuedInput<'a>, V: FnOnce(&'a str) -> Result<Vec<AgentContent<C>>, ()>>(
    command: &AgentCommand<C, M>, edit: Option<RetainedEdit<'a>>,
    source_id: &AgentCommandId, source_revision: u64, facts: F, canonical: V,
    first: Result<AgentCommand<C, M>, ()>, second: Result<AgentCommand<C, M>, ()>,
)
    requires
        edit matches Some(change) ==> {
            &&& retained_edit_answers(change, source_id, source_revision, facts, canonical)
            &&& retained_message_content(change, source_id, source_revision, facts, canonical)
        },
        effective_queued_command_rule(command, edit, source_id, source_revision, facts, canonical, first),
        effective_queued_command_rule(command, edit, source_id, source_revision, facts, canonical, second),
    ensures first == second,
{
}

}
