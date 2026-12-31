use cma_conversation_domain::queued_input_rules::{
    permits_queued_cancellation, permits_queued_edit, QueuedInput, QueuedInputActor,
    QueuedInputStatus,
};

const QUEUED: QueuedInput = QueuedInput {
    message: true,
    actor: QueuedInputActor::Owner,
    status: QueuedInputStatus::Queued,
    launch_grant: false,
    continuation: false,
    external_event: false,
    dispatched: false,
    observed: false,
    failed: false,
    targeted: false,
    untouched: true,
};

#[test]
fn queued_input_can_be_cancelled_until_the_runtime_has_it() {
    assert!(permits_queued_cancellation(QUEUED));
    assert!(permits_queued_cancellation(QueuedInput {
        untouched: false,
        ..QUEUED
    }));
    for change in [
        |input: &mut QueuedInput| input.message = false,
        |input: &mut QueuedInput| input.launch_grant = true,
        |input: &mut QueuedInput| input.dispatched = true,
        |input: &mut QueuedInput| input.observed = true,
        |input: &mut QueuedInput| input.failed = true,
        |input: &mut QueuedInput| input.targeted = true,
        |input: &mut QueuedInput| input.status = QueuedInputStatus::Other,
        |input: &mut QueuedInput| input.status = QueuedInputStatus::WaitingAction,
    ] {
        let mut input = QUEUED;
        change(&mut input);
        assert!(!permits_queued_cancellation(input), "{input:?}");
    }
    let waiting = QueuedInput {
        actor: QueuedInputActor::Channel,
        status: QueuedInputStatus::WaitingAction,
        ..QUEUED
    };
    assert!(permits_queued_cancellation(waiting));
    assert!(!permits_queued_cancellation(QueuedInput {
        untouched: false,
        ..waiting
    }));
}

#[test]
fn only_the_owners_own_message_can_be_edited() {
    assert!(permits_queued_edit(QUEUED));
    for change in [
        |input: &mut QueuedInput| input.message = false,
        |input: &mut QueuedInput| input.actor = QueuedInputActor::Channel,
        |input: &mut QueuedInput| input.actor = QueuedInputActor::Other,
        |input: &mut QueuedInput| input.continuation = true,
        |input: &mut QueuedInput| input.launch_grant = true,
        |input: &mut QueuedInput| input.external_event = true,
    ] {
        let mut input = QUEUED;
        change(&mut input);
        assert!(!permits_queued_edit(input), "{input:?}");
    }
}
