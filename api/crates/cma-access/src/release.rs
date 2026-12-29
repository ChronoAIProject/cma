//! Issue a release only for the exact current and admitted execution basis.

use cma_runtime_wire::resource_execution_protocol as wire;

use crate::revocations::{ExecutionError, ExecutionResult};

/// The body owner keeps this permit until every producer and transport has
/// closed. Dropping a handler or timing out never constructs a closure ACK.
pub struct OwnedReleasePermit {
    permit: wire::ReleasePermitV1,
}

impl OwnedReleasePermit {
    // formal: no decision — Borrow the exact issued wire permit.
    pub fn wire(&self) -> &wire::ReleasePermitV1 {
        &self.permit
    }
}

#[async_trait::async_trait]
pub trait ResourceReleaseGate: Send + Sync {
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    fn supported(&self) -> bool {
        false
    }
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    async fn challenge(
        &self,
        _release: &wire::ReleaseKey,
    ) -> ExecutionResult<wire::ReceiverChallengeV1> {
        Err(ExecutionError::Disabled)
    }
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    async fn admit(&self, _permit: OwnedReleasePermit) -> ExecutionResult<()> {
        Err(ExecutionError::Disabled)
    }
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    async fn continue_release(&self, _permit: OwnedReleasePermit) -> ExecutionResult<()> {
        Err(ExecutionError::Disabled)
    }
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    async fn install_barrier(
        &self,
        _request: &wire::BarrierRequestV1,
    ) -> ExecutionResult<wire::BarrierReceiptV1> {
        Err(ExecutionError::Disabled)
    }
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    async fn close(
        &self,
        _request: &wire::BarrierRequestV1,
    ) -> ExecutionResult<wire::ReleaseReceiptV1> {
        Err(ExecutionError::Disabled)
    }
    // formal: blocked — An unsupported release gate refuses every operation. | disabled release | The async-trait expansion returning the fixed refusal is unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
    async fn receipt(
        &self,
        _request: &wire::BarrierRequestV1,
    ) -> ExecutionResult<Option<wire::ReleaseReceiptV1>> {
        Err(ExecutionError::Disabled)
    }
}

#[derive(Default)]
pub struct UnsupportedReleaseGate;
impl ResourceReleaseGate for UnsupportedReleaseGate {}

#[async_trait::async_trait]
pub trait ReleaseIssuance: Send + Sync {
    type Authority: Sync;

    fn require_admitting(&self, authority: &Self::Authority) -> ExecutionResult<()>;
    async fn validate_live(&self, authority: &Self::Authority) -> ExecutionResult<()>;
    fn basis<'a>(&self, authority: &'a Self::Authority) -> &'a wire::ExecutionBasisV1;
    async fn issue(
        &self,
        authority: &Self::Authority,
        permit: &wire::ReleasePermitV1,
    ) -> ExecutionResult<wire::ReleasePermitV1>;
}

// formal: blocked — Preserve admitting, live, structural, basis and store refusal order. | ordered issuance | The ordered calls and results across the async ports are unproved. | release::release_preserves_refusal_order_and_returns_the_store_issued_permit
pub async fn issue_release<L: ReleaseIssuance>(
    ledger: &L,
    authority: &L::Authority,
    permit: &wire::ReleasePermitV1,
) -> ExecutionResult<OwnedReleasePermit> {
    ledger.require_admitting(authority)?;
    ledger.validate_live(authority).await?;
    permit.validate()?;
    crate::rules::matching_release_basis(&permit.basis == ledger.basis(authority))
        .map_err(|_| ExecutionError::AuthorityChanged)?;
    let permit = ledger.issue(authority, permit).await?;
    Ok(OwnedReleasePermit { permit })
}
