use layer2_core::sandbox::FirstMessageFailure;

pub(crate) fn first_message_retirement_cases(
    first: layer2_core::sandbox::FirstMessageRecord,
    dispatch_at: &str,
) -> [layer2_core::sandbox::FirstMessageRecord; 6] {
    let mut dispatched = first;
    dispatched
        .fence_dispatch_for(10, 3, 5, dispatch_at.into())
        .unwrap();
    let mut written = dispatched.clone();
    written.mark_write_confirmed(dispatch_at.into()).unwrap();
    let mut executing = written.clone();
    executing
        .mark_execution_observed(dispatch_at.into())
        .unwrap();
    let mut recovery = written.clone();
    recovery
        .require_recovery(
            FirstMessageFailure::new("test_write", "Write outcome unknown", false, dispatch_at)
                .unwrap(),
        )
        .unwrap();
    let mut pre_write_retry = dispatched.clone();
    pre_write_retry.retry_after_pre_write_failure().unwrap();
    let mut recovered_retry = recovery.clone();
    let digest = recovered_retry.payload_sha256.clone();
    recovered_retry
        .authorize_recovery(&digest, true, dispatch_at.into())
        .unwrap();

    [
        dispatched,
        written,
        executing,
        recovery,
        pre_write_retry,
        recovered_retry,
    ]
}

mod tests {
    include!("tests.rs");
}
