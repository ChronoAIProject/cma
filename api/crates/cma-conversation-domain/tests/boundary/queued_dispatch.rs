use cma_conversation_domain::queued_dispatch_recovery::{
    queued_dispatch_recovery, DispatchOperation, QueuedDispatch, QueuedDispatchRecovery,
};

const MESSAGE: QueuedDispatch<'static> = QueuedDispatch {
    first_unsettled: true,
    fenced: true,
    payload_sha256: "payload",
    fenced_at: Some("time"),
};
const OPERATION: DispatchOperation<'static> = DispatchOperation {
    fenced: true,
    in_active_turn: true,
    payload_sha256: Some("payload"),
    fenced_at: "time",
    fenced_seconds: Some(30),
};

fn recover(
    message: QueuedDispatch<'_>,
    operation: DispatchOperation<'_>,
    observed: Option<u64>,
) -> QueuedDispatchRecovery {
    queued_dispatch_recovery(true, Some(message), Some(operation), observed, 900)
}

#[test]
fn recovery_needs_the_stale_dispatch_of_this_message() {
    use QueuedDispatchRecovery::{Absent, Conflict, InvalidFence, InvalidObservation, Recover};
    assert_eq!(recover(MESSAGE, OPERATION, Some(930)), Recover);
    assert_eq!(recover(MESSAGE, OPERATION, Some(929)), Conflict);
    assert_eq!(recover(MESSAGE, OPERATION, Some(0)), Conflict);
    assert_eq!(recover(MESSAGE, OPERATION, None), InvalidObservation);
    let run = |working, message, operation| {
        queued_dispatch_recovery(working, message, operation, Some(930), 900)
    };
    assert_eq!(run(false, Some(MESSAGE), Some(OPERATION)), Conflict);
    assert_eq!(run(true, Some(MESSAGE), None), Conflict);
    assert_eq!(run(true, None, None), Absent);
    assert_eq!(run(false, None, Some(OPERATION)), Absent);
    let messages: [fn(&mut QueuedDispatch<'static>); 5] = [
        |message| message.first_unsettled = false,
        |message| message.fenced = false,
        |message| message.payload_sha256 = "other",
        |message| message.fenced_at = Some("other"),
        |message| message.fenced_at = None,
    ];
    for change in messages {
        let mut message = MESSAGE;
        change(&mut message);
        assert_eq!(recover(message, OPERATION, Some(930)), Conflict);
    }
    let operations: [fn(&mut DispatchOperation<'static>); 6] = [
        |operation| operation.fenced = false,
        |operation| operation.in_active_turn = false,
        |operation| operation.payload_sha256 = None,
        |operation| operation.payload_sha256 = Some("other"),
        |operation| operation.fenced_at = "other",
        |operation| operation.fenced_seconds = Some(u64::MAX),
    ];
    for change in operations {
        let mut operation = OPERATION;
        change(&mut operation);
        assert_eq!(recover(MESSAGE, operation, Some(930)), Conflict);
    }
    let undated = DispatchOperation {
        fenced_seconds: None,
        ..OPERATION
    };
    assert_eq!(recover(MESSAGE, undated, None), InvalidFence);
}
