verus! {

pub open spec fn runtime_untouched(input: QueuedInput) -> bool {
    !input.dispatched && !input.observed && !input.failed && !input.targeted
}

pub open spec fn queued_cancellation_rule(input: QueuedInput, allowed: bool) -> bool {
    let waiting = input.status is Queued
        || (input.status is WaitingAction && input.actor is Channel && input.untouched);
    allowed == (input.command is Message && !input.launch_grant && runtime_untouched(input) && waiting)
}

pub open spec fn queued_edit_rule(input: QueuedInput, allowed: bool) -> bool {
    let sender = input.actor is Human || input.actor is Api;
    let excluded = input.continuation || input.launch_grant || input.external_event;
    allowed == (input.command is Message && sender && !excluded)
}

}
