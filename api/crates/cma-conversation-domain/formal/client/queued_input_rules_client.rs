use cma_conversation_domain::queued_input_rules::{
    permits_queued_cancellation, permits_queued_edit, QueuedInput, QueuedInputCommand,
    QueuedInputStatus,
};
use cma_types::{resource_access::ResourceActor, LaunchId, SubjectId};
use vstd::prelude::*;

verus! {

pub fn check_queued_cancellation(input: QueuedInput<'_>, person: SubjectId, bridge: String, grant: String, platform: String, chat: String, sender: String) {
    let any = permits_queued_cancellation(input);
    assert(any ==> !input.dispatched && !input.launch_grant && input.command is Message);
    let human = ResourceActor::Human { subject: person };
    let channel = ResourceActor::Channel { bridge_id: bridge, grant_id: grant, platform, chat_id: chat, sender_id: sender };
    let queued = QueuedInput {
        command: QueuedInputCommand::Message, actor: &human, status: QueuedInputStatus::Queued,
        launch_grant: false, continuation: false, external_event: false, dispatched: false,
        observed: false, failed: false, targeted: false, untouched: true,
    };
    let waits = permits_queued_cancellation(queued);
    let sent = permits_queued_cancellation(QueuedInput { dispatched: true, ..queued });
    let steer = permits_queued_cancellation(QueuedInput { command: QueuedInputCommand::Steer, ..queued });
    let interrupt = permits_queued_cancellation(QueuedInput { command: QueuedInputCommand::Interrupt, ..queued });
    let answer = permits_queued_cancellation(QueuedInput { command: QueuedInputCommand::AnswerApproval, ..queued });
    let running = permits_queued_cancellation(QueuedInput { status: QueuedInputStatus::InProgress, ..queued });
    let completed = permits_queued_cancellation(QueuedInput { status: QueuedInputStatus::Completed, ..queued });
    let failed = permits_queued_cancellation(QueuedInput { status: QueuedInputStatus::Failed, ..queued });
    let cancelled = permits_queued_cancellation(QueuedInput { status: QueuedInputStatus::Cancelled, ..queued });
    let action = QueuedInput { status: QueuedInputStatus::WaitingAction, ..queued };
    let human_action = permits_queued_cancellation(action);
    let channel_action = permits_queued_cancellation(QueuedInput { actor: &channel, ..action });
    let worked = permits_queued_cancellation(QueuedInput { actor: &channel, untouched: false, ..action });
    assert(!steer && !interrupt && !answer);
    assert(!running && !completed && !failed && !cancelled);
    assert(waits && channel_action && !sent && !human_action && !worked); // checks queued_cancellation_rule with queued_input_rules_client::check_queued_cancellation in queued_input_rules::queued_input_can_be_cancelled_until_the_runtime_has_it
}

pub fn check_queued_edit(input: QueuedInput<'_>, person: SubjectId, caller: SubjectId, delegation: Option<String>, owner: SubjectId, launch: LaunchId, bridge: String, grant: String, platform: String, chat: String, sender: String) {
    let any = permits_queued_edit(input);
    assert(any ==> (input.actor is Human || input.actor is Api) && !input.launch_grant);
    let human = ResourceActor::Human { subject: person };
    let api = ResourceActor::Api { subject: caller, delegation_id: delegation };
    let trigger = ResourceActor::Trigger { subject: owner, launch_id: launch };
    let channel = ResourceActor::Channel { bridge_id: bridge, grant_id: grant, platform, chat_id: chat, sender_id: sender };
    let own = QueuedInput {
        command: QueuedInputCommand::Message, actor: &human, status: QueuedInputStatus::Queued,
        launch_grant: false, continuation: false, external_event: false, dispatched: false,
        observed: false, failed: false, targeted: false, untouched: true,
    };
    let by_human = permits_queued_edit(own);
    let by_api = permits_queued_edit(QueuedInput { actor: &api, ..own });
    let by_trigger = permits_queued_edit(QueuedInput { actor: &trigger, ..own });
    let by_channel = permits_queued_edit(QueuedInput { actor: &channel, ..own });
    let steer = permits_queued_edit(QueuedInput { command: QueuedInputCommand::Steer, ..own });
    let continued = permits_queued_edit(QueuedInput { continuation: true, ..own });
    let event = permits_queued_edit(QueuedInput { external_event: true, ..own });
    assert(by_human && by_api && !by_trigger && !by_channel && !steer && !continued && !event); // checks queued_edit_rule with queued_input_rules_client::check_queued_edit in queued_input_rules::only_a_persons_or_api_callers_message_can_be_edited
}

}
