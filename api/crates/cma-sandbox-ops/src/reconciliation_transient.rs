//! Attempt-scoped recognition of runtime failures at startup binding.
//!
//! Runtime and store failures share `SandboxStoreError::Unavailable`. An
//! attempt records the classified adapter failure and uses it only if the
//! attempt returns that mapped store error.
use std::{cell::RefCell, future::Future};

use layer2_core::sandbox::SandboxStoreError;
use layer3_adapter::AdapterError;

tokio::task_local! {
    static FAILURE: RefCell<Option<(String, StartupFailure)>>;
}

pub use crate::review_rules::StartupFailure;
use crate::review_rules::{startup_correlation, startup_provider_failure, ProviderFailure};

// formal: core — Project exact legacy adapter error kind to its proved startup diagnostic and record the original store error | review_rules::startup_provider_failure
pub fn provider_error(error: AdapterError) -> SandboxStoreError {
    let kind = match error {
        AdapterError::Unavailable(_) => ProviderFailure::Unavailable,
        AdapterError::Rejected(_) => ProviderFailure::Rejected,
        AdapterError::OperationIdentityConflict(_) => ProviderFailure::IdentityConflict,
        AdapterError::AdmittedSandboxSpecDrift => ProviderFailure::SpecDrift,
        AdapterError::NativePoolConfigurationDrift => ProviderFailure::PoolDrift,
        AdapterError::NativePoolDefinitionAbsent { .. } => ProviderFailure::PoolAbsent,
        _ => ProviderFailure::Other,
    };
    let failure = startup_provider_failure(kind);
    record(error, failure)
}

// formal: blocked — Legacy AdapterError and Tokio task-local record are paired with the fixed native-home classification | public_attachment_refusals_are_distinct
pub fn native_home_identity(error: AdapterError) -> SandboxStoreError {
    record(error, Some(StartupFailure::NativeHomeIdentity))
}

// formal: blocked — Task-local RefCell and error formatting; maps exact failure for the matching attempt | inspection_header_rule
fn record(error: AdapterError, failure: Option<StartupFailure>) -> SandboxStoreError {
    let mapped = SandboxStoreError::Unavailable(format!(
        "sandbox runtime authority is unavailable: {error}"
    ));
    if let (Some(failure), SandboxStoreError::Unavailable(message)) = (failure, &mapped) {
        let _ = FAILURE.try_with(|slot| *slot.borrow_mut() = Some((message.clone(), failure)));
    }
    mapped
}

// formal: blocked — Async task-local store observation; exact returned error correlation is proved and covered through the scoped entry point | reconciliation_boundary::only_the_attempts_own_transient_runtime_failure_is_transient
pub async fn classify<T>(
    attempt: impl Future<Output = Result<T, SandboxStoreError>>,
) -> (Result<T, SandboxStoreError>, Option<StartupFailure>) {
    FAILURE
        .scope(RefCell::new(None), async {
            let result = attempt.await;
            let failure = match &result {
                Err(SandboxStoreError::Unavailable(message)) => FAILURE.with(|slot| {
                    slot.borrow()
                        .as_ref()
                        .filter(|(recorded, _)| startup_correlation(recorded, message))
                        .map(|(_, failure)| *failure)
                }),
                _ => None,
            };
            (result, failure)
        })
        .await
}

#[cfg(test)]
#[path = "reconciliation_transient_tests.rs"]
mod tests;
