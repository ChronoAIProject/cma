//! Settle a claimed Home or credential debt together with its local custody.

use bson::Document;
use cma_types::{CompensationDebtKind, OutboxStatus};

use crate::{
    outbox_candidate::{CANDIDATE_LINEAGE_FIELDS, RETIREMENT_CREDENTIAL_SUPPLEMENT},
    outbox_custody_rules::{
        custody_abort_route, custody_attempt_left, custody_commit_route, custody_exact_readback,
        custody_lineage, custody_parent_effect, custody_supplement_unlinked, custody_write_matched,
        custody_write_route, CustodyAbortRoute, CustodyCommit, CustodyCommitRoute,
        CustodyInvalidPayload, CustodyParentEffect, CustodyStageAbort, CustodyWriteRoute,
    },
    outbox_debt_rules::{credential_custody_action, CustodyAction},
};

#[async_trait::async_trait]
pub trait OutboxCustodyPort: Sync {
    type Transaction: Send;
    type Claim: Sync;
    type Debt: Send + Sync;
    type Error: Send;

    async fn wait_before_attempt(&self, attempt: usize);
    async fn begin(&self) -> Result<Self::Transaction, Self::Error>;
    async fn commit(&self, tx: &mut Self::Transaction) -> CustodyCommit<Self::Error>;
    async fn abort(&self, tx: &mut Self::Transaction) -> Result<(), Self::Error>;
    async fn readback(&self, claim: &Self::Claim, evidence: &str) -> Result<bool, Self::Error>;
    async fn claimed_row(
        &self,
        tx: &mut Self::Transaction,
        filter: &Document,
    ) -> Result<Option<Document>, Self::Error>;
    fn candidate(&self, row: &Document) -> Result<Self::Debt, Self::Error>;
    fn kind(&self, debt: &Self::Debt) -> CompensationDebtKind;
    fn invalid_payload(&self, debt: &Self::Debt) -> bool;
    async fn mark_failed_home_released(
        &self,
        tx: &mut Self::Transaction,
        debt: &Self::Debt,
    ) -> Result<(), Self::Error>;
    async fn credential_parent(
        &self,
        tx: &mut Self::Transaction,
        debt: &Self::Debt,
    ) -> Result<Option<Document>, Self::Error>;
    async fn supplemental_parent(&self, debt: &Self::Debt)
        -> Result<Option<Document>, Self::Error>;
    fn authorizes_credential(&self, parent: Option<&Document>, debt: &Self::Debt) -> bool;
    async fn fence_credential_parent(
        &self,
        tx: &mut Self::Transaction,
        debt: &Self::Debt,
    ) -> Result<u64, Self::Error>;
    async fn finalize_credential(
        &self,
        tx: &mut Self::Transaction,
        debt: &Self::Debt,
    ) -> Result<(), Self::Error>;
    async fn write_settlement(
        &self,
        tx: &mut Self::Transaction,
        filter: &Document,
        update: &Document,
    ) -> Result<u64, Self::Error>;
    fn abort_observation(&self, error: Self::Error, retry: bool) -> CustodyStageAbort<Self::Error>;
    fn invalid_payload_error(&self, changed: CustodyInvalidPayload) -> Self::Error;
    fn invalid_evidence(&self) -> Self::Error;
    fn exhausted(&self) -> Self::Error;
    fn superseded(&self) -> Self::Error;
}

// formal: blocked — Read the BSON kind field and send the exact observation to custody_write_route. | outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
pub fn claimed_custody_write_route(
    status: OutboxStatus,
    claim: &Document,
    caller_tx: bool,
) -> CustodyWriteRoute {
    custody_write_route(status, claim.get_str("kind").ok(), caller_tx)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustodySettlement {
    Applied,
    Superseded,
}

// formal: blocked — Read the BSON evidence and drive the original guarded session with custody_attempt_left, custody_commit_route, custody_exact_readback and custody_abort_route. | outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
pub async fn settle_custody<P: OutboxCustodyPort>(
    port: &P,
    filter: &Document,
    update: &Document,
    claim: &P::Claim,
    budget: usize,
) -> Result<CustodySettlement, P::Error> {
    let evidence = update
        .get_document("$set")
        .and_then(|set| set.get_document("settlement"))
        .and_then(|settlement| settlement.get_str("evidence_id"))
        .map_err(|_| port.invalid_evidence())?;
    for attempt in 0..budget {
        port.wait_before_attempt(attempt).await;
        let retry = custody_attempt_left(attempt, budget);
        let mut tx = port.begin().await?;
        match stage(port, &mut tx, filter, update).await {
            Ok(true) => match custody_commit_route(port.commit(&mut tx).await, retry) {
                CustodyCommitRoute::Applied => return Ok(CustodySettlement::Applied),
                CustodyCommitRoute::Retry => continue,
                CustodyCommitRoute::ReadBack(error) => {
                    let found = port.readback(claim, evidence).await?;
                    return custody_exact_readback(found, error)
                        .map(|()| CustodySettlement::Applied);
                }
                CustodyCommitRoute::Fail(error) => return Err(error),
            },
            other => {
                port.abort(&mut tx).await?;
                let observation = match other {
                    Ok(_) => CustodyStageAbort::NotCurrent,
                    Err(error) => port.abort_observation(error, retry),
                };
                match custody_abort_route(observation, retry) {
                    CustodyAbortRoute::Superseded => return Ok(CustodySettlement::Superseded),
                    CustodyAbortRoute::Retry => (),
                    CustodyAbortRoute::Fail(error) => return Err(error),
                }
            }
        }
    }
    Err(port.exhausted())
}

// formal: blocked — Await the claimed row, project the existing candidate, and run custody_parent_effect and custody_write_matched around the original effects. | outbox_custody::custody_preserves_abort_retry_and_exact_unknown_readback
async fn stage<P: OutboxCustodyPort>(
    port: &P,
    tx: &mut P::Transaction,
    filter: &Document,
    update: &Document,
) -> Result<bool, P::Error> {
    let Some(row) = port.claimed_row(tx, filter).await? else {
        return Ok(false);
    };
    let debt = port.candidate(&row)?;
    match custody_parent_effect(port.kind(&debt), port.invalid_payload(&debt))
        .map_err(|changed| port.invalid_payload_error(changed))?
    {
        CustodyParentEffect::Home => port.mark_failed_home_released(tx, &debt).await?,
        CustodyParentEffect::Credential => stage_credential(port, tx, &row, &debt).await?,
    }
    Ok(custody_write_matched(
        port.write_settlement(tx, filter, update).await?,
    ))
}

// formal: blocked — Observe the BSON lineage fields and parent seal before executing the proved credential_custody_action; custody_write_matched confirms the parent fence. | outbox_custody::custody_fences_the_existing_parent_before_credential_finalization
async fn stage_credential<P: OutboxCustodyPort>(
    port: &P,
    tx: &mut P::Transaction,
    row: &Document,
    debt: &P::Debt,
) -> Result<(), P::Error> {
    let [issuance, supplement] = CANDIDATE_LINEAGE_FIELDS;
    let lineage = custody_lineage(row.contains_key(issuance), row.contains_key(supplement));
    let parent = port.credential_parent(tx, debt).await?;
    let sealed = !lineage && port.authorizes_credential(parent.as_ref(), debt);
    match credential_custody_action(lineage, sealed, parent.is_some()) {
        CustodyAction::Ordinary => Ok(()),
        CustodyAction::Superseded => Err(port.superseded()),
        CustodyAction::Fence => {
            // The parent write serializes against a concurrent seal replay, admission or purge.
            if !custody_write_matched(port.fence_credential_parent(tx, debt).await?) {
                return Err(port.superseded());
            }
            port.finalize_credential(tx, debt).await
        }
    }
}

// formal: blocked — Read the original supplemental marker and parent seal for custody_supplement_unlinked. | outbox_custody::custody_fences_the_existing_parent_before_credential_finalization
pub async fn unlinked_supplement<P: OutboxCustodyPort>(
    port: &P,
    row: &Document,
    debt: &P::Debt,
) -> Result<bool, P::Error> {
    if !row.contains_key(RETIREMENT_CREDENTIAL_SUPPLEMENT) {
        return Ok(false);
    }
    let parent = port.supplemental_parent(debt).await?;
    Ok(custody_supplement_unlinked(
        port.authorizes_credential(parent.as_ref(), debt),
    ))
}
