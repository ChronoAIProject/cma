use super::*;

#[tokio::test]
async fn interruption_cause_is_committed_with_recovery_and_stale_retry_cannot_replace_it() {
    let (store, original) = fixture(vec![], true);
    let mut request = loss_request(&original);
    request.interruption_cause = SandboxInterruptionCause::OutOfMemory;
    store.recover_runtime_loss(request.clone()).await.unwrap();
    let recovered = store.get_sandbox(&original.id).await.unwrap().unwrap();
    let interruption = recovered.lifecycle.interruption.as_ref().unwrap();
    assert_eq!(interruption.cause, SandboxInterruptionCause::OutOfMemory);
    assert_eq!(interruption.detected_at, request.observed_at);
    assert_eq!(
        interruption.memory_limit_mib,
        original.profile.content.memory_mib
    );
    assert_eq!(
        recovered
            .lifecycle
            .operation
            .as_ref()
            .unwrap()
            .authority()
            .requested_at,
        interruption.detected_at
    );
    request.interruption_cause = SandboxInterruptionCause::RuntimeUnavailable;
    assert_eq!(
        store.recover_runtime_loss(request).await.unwrap(),
        SandboxRuntimeLossOutcome::Superseded
    );
    assert_eq!(
        store
            .get_sandbox(&original.id)
            .await
            .unwrap()
            .unwrap()
            .lifecycle
            .interruption,
        recovered.lifecycle.interruption
    );
}

#[test]
fn old_lifecycle_records_remain_readable_and_optional_interruption_round_trips() {
    let mut sandbox = sandbox();
    let old = serde_json::to_value(&sandbox).unwrap();
    assert!(old["lifecycle"].get("interruption").is_none());
    assert_eq!(serde_json::from_value::<Sandbox>(old).unwrap(), sandbox);

    sandbox.lifecycle.interruption = Some(SandboxInterruption {
        cause: SandboxInterruptionCause::OutOfMemory,
        detected_at: NOW.into(),
        memory_limit_mib: sandbox.profile.content.memory_mib,
    });
    let current = serde_json::to_value(&sandbox).unwrap();
    assert_eq!(serde_json::from_value::<Sandbox>(current).unwrap(), sandbox);
}
