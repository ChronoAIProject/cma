use cma_conversation_domain::queued_input_rules::{
    permits_queued_cancellation, permits_queued_edit, QueuedInput, QueuedInputCommand,
    QueuedInputStatus,
};
use cma_types::{resource_access::ResourceActor, LaunchId, SubjectId};

fn human() -> ResourceActor {
    ResourceActor::Human {
        subject: SubjectId::new("owner"),
    }
}

fn channel() -> ResourceActor {
    ResourceActor::Channel {
        bridge_id: "bridge".into(),
        grant_id: "grant".into(),
        platform: "chat".into(),
        chat_id: "room".into(),
        sender_id: "sender".into(),
    }
}

fn queued(actor: &ResourceActor) -> QueuedInput<'_> {
    QueuedInput {
        command: QueuedInputCommand::Message,
        actor,
        status: QueuedInputStatus::Queued,
        launch_grant: false,
        continuation: false,
        external_event: false,
        dispatched: false,
        observed: false,
        failed: false,
        targeted: false,
        untouched: true,
    }
}

#[test]
fn queued_input_can_be_cancelled_until_the_runtime_has_it() {
    let (human, channel) = (human(), channel());
    assert!(permits_queued_cancellation(queued(&human)));
    assert!(permits_queued_cancellation(QueuedInput {
        untouched: false,
        ..queued(&human)
    }));
    for change in [
        |input: &mut QueuedInput<'_>| input.command = QueuedInputCommand::Steer,
        |input: &mut QueuedInput<'_>| input.command = QueuedInputCommand::Interrupt,
        |input: &mut QueuedInput<'_>| input.command = QueuedInputCommand::AnswerApproval,
        |input: &mut QueuedInput<'_>| input.launch_grant = true,
        |input: &mut QueuedInput<'_>| input.dispatched = true,
        |input: &mut QueuedInput<'_>| input.observed = true,
        |input: &mut QueuedInput<'_>| input.failed = true,
        |input: &mut QueuedInput<'_>| input.targeted = true,
        |input: &mut QueuedInput<'_>| input.status = QueuedInputStatus::InProgress,
        |input: &mut QueuedInput<'_>| input.status = QueuedInputStatus::WaitingAction,
        |input: &mut QueuedInput<'_>| input.status = QueuedInputStatus::Completed,
        |input: &mut QueuedInput<'_>| input.status = QueuedInputStatus::Failed,
        |input: &mut QueuedInput<'_>| input.status = QueuedInputStatus::Cancelled,
    ] {
        let mut input = queued(&human);
        change(&mut input);
        assert!(!permits_queued_cancellation(input), "{input:?}");
    }
    let waiting = QueuedInput {
        status: QueuedInputStatus::WaitingAction,
        ..queued(&channel)
    };
    assert!(permits_queued_cancellation(waiting));
    assert!(!permits_queued_cancellation(QueuedInput {
        untouched: false,
        ..waiting
    }));
}

#[test]
fn only_a_persons_or_api_callers_message_can_be_edited() {
    let human = human();
    let api = ResourceActor::Api {
        subject: SubjectId::new("owner"),
        delegation_id: Some("delegation".into()),
    };
    let trigger = ResourceActor::Trigger {
        subject: SubjectId::new("owner"),
        launch_id: LaunchId("launch".into()),
    };
    assert!(permits_queued_edit(queued(&human)));
    assert!(permits_queued_edit(queued(&api)));
    assert!(!permits_queued_edit(queued(&trigger)));
    assert!(!permits_queued_edit(queued(&channel())));
    for change in [
        |input: &mut QueuedInput<'_>| input.command = QueuedInputCommand::Steer,
        |input: &mut QueuedInput<'_>| input.command = QueuedInputCommand::Interrupt,
        |input: &mut QueuedInput<'_>| input.command = QueuedInputCommand::AnswerApproval,
        |input: &mut QueuedInput<'_>| input.continuation = true,
        |input: &mut QueuedInput<'_>| input.launch_grant = true,
        |input: &mut QueuedInput<'_>| input.external_event = true,
    ] {
        let mut input = queued(&human);
        change(&mut input);
        assert!(!permits_queued_edit(input), "{input:?}");
    }
}
