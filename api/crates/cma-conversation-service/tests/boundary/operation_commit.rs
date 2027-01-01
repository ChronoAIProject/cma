#[test]
fn write_retry_keeps_the_original_prepared_operation_or_error() {
    use cma_conversation_service::operation_commit::rules::{operation_write_retry, OperationWrite};

    assert_eq!(
        operation_write_retry::<u32, &str>(Ok(29)),
        OperationWrite::Dispatch(29)
    );
    assert_eq!(
        operation_write_retry::<u32, &str>(Err(None)),
        OperationWrite::Retry
    );
    assert_eq!(
        operation_write_retry::<u32, &str>(Err(Some("original refusal"))),
        OperationWrite::Refuse("original refusal")
    );
}

#[test]
fn operation_commit_keeps_exact_admission_fences() {
    use cma_conversation_service::operation_commit::rules::{
        operation_fences, operation_last_sequence, operation_revision, OperationFences, Revision,
    };
    assert!(operation_revision(u64::MAX, u64::MAX) == Revision::Overflow);
    assert!(operation_revision(7, 8) == Revision::Preserve(8));
    assert!(operation_revision(7, 7) == Revision::Advance(8));
    assert_eq!(operation_last_sequence(u64::MAX, 1), None);
    assert_eq!(operation_last_sequence(9, 3), Some(12));
    assert_eq!(operation_last_sequence(u64::MAX, 0), Some(u64::MAX));
    let facts = OperationFences {
        settings: Some(1u8),
        command: Some(2u16),
        execution: Some(3u32),
        trigger: Some(4u64),
    };
    let ordinary = operation_fences(None::<&u64>, facts);
    assert!(
        ordinary.settings.is_none()
            && ordinary.command.is_none()
            && ordinary.execution.is_none()
            && ordinary.trigger.is_none()
    );
    let guarded = operation_fences(Some(&7u64), facts);
    assert_eq!(guarded.settings, Some(1));
    assert_eq!(guarded.command, Some(2));
    assert_eq!(guarded.execution, Some(3));
    assert_eq!(guarded.trigger, Some(4));
}
