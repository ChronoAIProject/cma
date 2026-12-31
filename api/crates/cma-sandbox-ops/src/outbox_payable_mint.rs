//! Whether one referenced credential debt pays a retirement's exact Mint.

use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::outbox_payable_mint_rules::{
    payable_kind, payable_payload, payable_phase, payable_request, payable_scope_field,
    PayablePayload, PayablePhase, PayableRequest,
};

#[async_trait::async_trait]
pub trait PayableMintPort: Sync {
    type Error: Send;
    type Row: Send;
    type Transaction: Send;

    fn verify_identity(&self) -> Result<(), Self::Error>;
    fn invalid_mint(&self) -> Self::Error;
    fn kind(&self) -> Result<CompensationDebtKind, Self::Error>;
    fn owner(&self) -> Result<&str, Self::Error>;
    fn sandbox(&self) -> Result<&str, Self::Error>;
    fn matches_retirement(&self) -> Result<bool, Self::Error>;
    fn status(&self) -> Result<OutboxStatus, Self::Error>;
    async fn settled(&self, tx: &mut Self::Transaction) -> Result<bool, Self::Error>;
    fn pending_state(&self) -> Result<bool, Self::Error>;
    fn source_guard(&self) -> Result<Option<&str>, Self::Error>;
    async fn read_guard(
        &self,
        tx: &mut Self::Transaction,
        key: &str,
    ) -> Result<Option<Self::Row>, Self::Error>;
    fn linked_guard(&self, guard: &Self::Row) -> bool;
    fn payload(&self) -> Result<PayablePayload, Self::Error>;
}

// formal: blocked — Read the original stored envelope, phase and source guard through the same transaction. The payable Mint rules qualify the request, scope, phase and complete target. | outbox_payable_mint::payable_mint_preserves_read_order_and_refusals
pub async fn reference_payable_mint<P: PayableMintPort>(
    port: &P,
    tx: &mut P::Transaction,
    retirement_owner: &str,
    retirement_sandbox: &str,
    request: PayableRequest<'_>,
) -> Result<bool, P::Error> {
    port.verify_identity()?;
    let mint = payable_request(request).ok_or_else(|| port.invalid_mint())?;
    if !payable_kind(port.kind()?)
        || !payable_scope_field(port.owner()?, retirement_owner)
        || !payable_scope_field(port.sandbox()?, retirement_sandbox)
        || !port.matches_retirement()?
    {
        return Ok(false);
    }
    let phase_valid = match payable_phase(port.status()?) {
        PayablePhase::Settled => port.settled(tx).await?,
        PayablePhase::Pending => pending_phase_valid(port, tx).await?,
        PayablePhase::Refused => false,
    };
    Ok(phase_valid && payable_payload(port.payload()?, &mint))
}

// formal: blocked — Await the original source-guard lookup and check its original linkage to the same row. | outbox_payable_mint::payable_mint_reads_the_exact_source_guard_before_the_payload
async fn pending_phase_valid<P: PayableMintPort>(
    port: &P,
    tx: &mut P::Transaction,
) -> Result<bool, P::Error> {
    if !port.pending_state()? {
        return Ok(false);
    }
    let Some(source_key) = port.source_guard()? else {
        return Ok(true);
    };
    let Some(source) = port.read_guard(tx, source_key).await? else {
        return Ok(false);
    };
    Ok(port.linked_guard(&source))
}
