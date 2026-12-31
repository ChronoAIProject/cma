use cma_conversation_domain::queued_input_rules::{
    permits_queued_cancellation, permits_queued_edit, QueuedInput, QueuedInputActor,
    QueuedInputStatus,
};
use vstd::prelude::*;

verus! {

pub fn check_queued_cancellation(input: QueuedInput) {
    let any = permits_queued_cancellation(input);
    assert(any ==> !input.dispatched && !input.launch_grant && !(input.status is Other));
    let queued = QueuedInput {
        message: true, actor: QueuedInputActor::Owner, status: QueuedInputStatus::Queued,
        launch_grant: false, continuation: false, external_event: false, dispatched: false,
        observed: false, failed: false, targeted: false, untouched: true,
    };
    let waits = permits_queued_cancellation(queued);
    let sent = permits_queued_cancellation(QueuedInput { dispatched: true, ..queued });
    let action = QueuedInput { status: QueuedInputStatus::WaitingAction, ..queued };
    let owner_action = permits_queued_cancellation(action);
    let channel_action = permits_queued_cancellation(QueuedInput { actor: QueuedInputActor::Channel, ..action });
    let worked = permits_queued_cancellation(QueuedInput { actor: QueuedInputActor::Channel, untouched: false, ..action });
    assert(waits && channel_action && !sent && !owner_action && !worked); // checks queued_cancellation_rule with queued_input_rules_client::check_queued_cancellation in queued_input_rules::queued_input_can_be_cancelled_until_the_runtime_has_it
}

pub fn check_queued_edit(input: QueuedInput) {
    let any = permits_queued_edit(input);
    assert(any ==> input.actor is Owner && !input.launch_grant);
    let own = QueuedInput {
        message: true, actor: QueuedInputActor::Owner, status: QueuedInputStatus::Queued,
        launch_grant: false, continuation: false, external_event: false, dispatched: false,
        observed: false, failed: false, targeted: false, untouched: true,
    };
    let editable = permits_queued_edit(own);
    let channel = permits_queued_edit(QueuedInput { actor: QueuedInputActor::Channel, ..own });
    let continued = permits_queued_edit(QueuedInput { continuation: true, ..own });
    let event = permits_queued_edit(QueuedInput { external_event: true, ..own });
    assert(editable && !channel && !continued && !event); // checks queued_edit_rule with queued_input_rules_client::check_queued_edit in queued_input_rules::only_the_owners_own_message_can_be_edited
}

}
