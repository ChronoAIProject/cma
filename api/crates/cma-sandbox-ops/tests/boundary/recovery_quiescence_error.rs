use cma_sandbox_ops::recovery_quiescence_error::recovery_failure;
use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;

#[test]
fn all_provider_errors_keep_the_original_quiescence_result() {
    let mut transient = 0;
    for error in super::receiver_incarnation::all_adapter_errors() {
        let expected = match &error {
            AdapterError::NativeClaimNotReady(_)
            | AdapterError::RuntimeStartupHold(_)
            | AdapterError::Unavailable(_)
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::TransactionCleanupCapacityExhausted
            | AdapterError::AtCapacity(_)
            | AdapterError::InputAuthorityUnavailable(_)
            | AdapterError::PromptNotWritten(_)
            | AdapterError::RuntimeLedgerHold(_) => {
                transient += 1;
                SandboxStoreError::Unavailable("original runtime quiescence is incomplete".into())
            }
            _ => SandboxStoreError::Corrupt(
                "original runtime recovery evidence requires external action".into(),
            ),
        };
        assert_eq!(recovery_failure(error.clone()), expected, "{error:?}");
    }
    assert_eq!(transient, 9);
}
