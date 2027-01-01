//! Validate the provider's returned evidence before releasing local custody.
use super::adapter::Refusal;
use std::future::Future;

// formal: blocked — Retain the actual typed receipt until validation and both comparisons succeed. | Provider finalization and local state futures | finality_scope binds the original receipt and operation before release. | hosted_finality::invalid_receipt_retains_state
pub async fn finalize<R, E: From<Refusal>>(
    operation: &str,
    dispatch: impl Future<Output = Result<R, E>>,
    validate: impl FnOnce(&R) -> Result<(), E>,
    same_original: impl FnOnce(&R) -> bool,
    deletion: impl FnOnce(&R) -> &str,
    release: impl Future<Output = ()>,
) -> Result<R, E> {
    let receipt = dispatch.await?;
    validate(&receipt)?;
    if !super::adapter_access::finality_scope(
        same_original(&receipt),
        operation,
        deletion(&receipt),
    ) {
        return Err(Refusal::Rejected("provider returned another runtime finality receipt").into());
    }
    release.await;
    Ok(receipt)
}

// formal: blocked — Await provider success before forgetting a retained runtime. | Provider and lock futures | Only a successful retirement or teardown may release local state. | hosted_finality::failed_retirement_retains_state
pub async fn retire<E>(
    provider: impl Future<Output = Result<(), E>>,
    release: impl Future<Output = ()>,
) -> Result<(), E> {
    provider.await?;
    release.await;
    Ok(())
}
