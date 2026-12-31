//! Settle Home and credential debts together with their local custody.

use super::*;
use crate::store::{
    account_erasure::retirement_deferral::SUPPLEMENT,
    finalize_retired_credential_custody,
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, transient_retry_delay,
        TRANSACTION_ATTEMPTS,
    },
    sandbox_transactions::atomic_retire::Seal,
    transaction_terminal::GuardedTerminal as _,
};
use cma_sandbox_ops::outbox_debt_rules::{credential_custody_action, CustodyAction};
use mongodb::{ClientSession, Database};

#[path = "custody_policy.rs"]
mod policy;
use policy::{
    custody_abort, custody_commit, custody_readback, custody_stage, AbortStep, CommitStep,
    StageFailure, StageStep,
};

/// Sealed lineage that binds a credential debt to its retirement's custody.
/// Both join the exact effect predicate, so absence stays absent on history.
pub(super) const LINEAGE_FIELDS: [&str; 2] = [CREDENTIAL_ISSUANCE_AUTHORITY, SUPPLEMENT];

/// Parent counter each custody settlement increments as its write fence.
pub(super) const PARENT_FENCE: &str = "retirement_custody_fence";

pub(super) fn requires_transaction(effect: &Document) -> bool {
    matches!(
        effect.get_str("kind"),
        Ok("credential_revoke" | "home_storage_release")
    )
}

pub(super) enum CustodySettlement<'a> {
    Claimed { filter: Document, update: Document },
    Expired(super::expiry::ExpirySettlement<'a>),
}

impl OutboxDebtStore {
    /// Re-read the exact claimed row, finalize its qualified local custody and
    /// commit the settlement together. An unknown commit is decided by exact
    /// readback of the settlement this claim wrote.
    pub(super) async fn settle_with_custody(
        &self,
        filter: Document,
        update: Document,
        claim: &ClaimToken,
    ) -> Result<WriteDisposition, WriterError> {
        let evidence = update
            .get_document("$set")
            .and_then(|set| set.get_document("settlement"))
            .and_then(|settlement| settlement.get_str("evidence_id"))
            .map_err(|_| WriterError::Invalid("settlement evidence id"))?
            .to_owned();
        let readback = doc! {
            "_id": &claim.debt_key, "status": SETTLED.as_str(),
            "claim_revision": signed(claim.revision)?, "claim": {"$exists": false},
            "settlement.evidence_id": evidence,
        };
        self.commit_custody(readback, CustodySettlement::Claimed { filter, update })
            .await
    }

    // formal: blocked — Apply the custody disposition at each transaction step. | mongodb::ClientSession and Collection::find_one | Guarded terminal commands and exact readback require the driver. | retirement_expiry_two_workers_commit_custody_once
    pub(super) async fn commit_custody(
        &self,
        readback: Document,
        settlement: CustodySettlement<'_>,
    ) -> Result<WriteDisposition, WriterError> {
        let client = self.rows.client();
        let database = client.database(&self.rows.namespace().db);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
            let retry = attempt + 1 < TRANSACTION_ATTEMPTS;
            let mut session = client.start_session().await?;
            start_transaction(&mut session).await?;
            let staged = match &settlement {
                CustodySettlement::Claimed { filter, update } => {
                    stage(&self.rows, &mut session, &database, filter, update).await
                }
                CustodySettlement::Expired(expiry) => {
                    self.stage_expiry(&mut session, &database, expiry).await
                }
            };
            match custody_stage(staged) {
                StageStep::Commit => {
                    match custody_commit(commit_transaction(&mut session).await, retry) {
                        CommitStep::Applied => return Ok(WriteDisposition::Applied(SETTLED)),
                        CommitStep::Retry => continue,
                        CommitStep::Readback(error) => {
                            let found = self
                                .rows
                                .find_one(readback)
                                .projection(doc! {"_id": 1})
                                .await?
                                .is_some();
                            custody_readback(found, error)?;
                            return Ok(WriteDisposition::Applied(SETTLED));
                        }
                        CommitStep::Failed(error) => return Err(error.into()),
                    }
                }
                StageStep::Abort(failure) => {
                    session.abort_guarded().await?;
                    let failure = failure.map(|error| match error {
                        WriterError::Superseded => StageFailure::Superseded,
                        WriterError::Mongo(ref source) if retry && is_transient(source) => {
                            StageFailure::Retryable(error)
                        }
                        _ => StageFailure::Failed(error),
                    });
                    match custody_abort(failure, retry) {
                        AbortStep::Superseded => return Ok(WriteDisposition::Superseded),
                        AbortStep::Retry => continue,
                        AbortStep::Failed(error) => return Err(error),
                    }
                }
            }
        }
        Err(WriterError::Invalid("custody settlement attempts"))
    }
}

/// Stage the exact claimed row's custody finalization and settlement. False
/// means the claim no longer matches and nothing may be written.
async fn stage(
    rows: &mongodb::Collection<Document>,
    session: &mut ClientSession,
    database: &Database,
    filter: &Document,
    update: &Document,
) -> Result<bool, WriterError> {
    let Some(row) = rows.find_one(filter.clone()).session(&mut *session).await? else {
        return Ok(false);
    };
    let debt = candidate(&row)?;
    if matches!(debt.payload, DebtPayload::Invalid(_)) {
        let reason = match debt.kind {
            CompensationDebtKind::HomeStorageRelease => {
                "claimed Home debt changed before settlement"
            }
            _ => "claimed credential debt changed before settlement",
        };
        return Err(WriterError::Invalid(reason));
    }
    let parents = database.collection::<Document>("sandboxes");
    if debt.kind == CompensationDebtKind::HomeStorageRelease {
        let mut failed = parent_filter(&debt);
        failed.extend(doc! {"status": "failed", "retired_at": Bson::Null});
        parents
            .update_one(failed, doc! {"$set": {"op_home_released": true}})
            .session(&mut *session)
            .await?;
    } else {
        stage_credential(session, database, &parents, &row, &debt).await?;
    }
    let changed = rows
        .update_one(filter.clone(), update.clone())
        .session(&mut *session)
        .await?;
    Ok(changed.matched_count == 1)
}

async fn stage_credential(
    session: &mut ClientSession,
    database: &Database,
    parents: &mongodb::Collection<Document>,
    row: &Document,
    debt: &DebtCandidate,
) -> Result<(), WriterError> {
    let lineage = LINEAGE_FIELDS.iter().any(|field| row.contains_key(field));
    let parent = parents
        .find_one(parent_filter(debt))
        .session(&mut *session)
        .await?;
    let sealed = !lineage && sealed(parent.as_ref(), debt);
    match credential_custody_action(lineage, sealed, parent.is_some()) {
        CustodyAction::Ordinary => return Ok(()),
        CustodyAction::Superseded => return Err(WriterError::Superseded),
        CustodyAction::Fence => {
            // A real parent write conflicts with any concurrent seal replay,
            // supplemental admission or purge. A snapshot read alone permits skew.
            let fenced = parents
                .update_one(parent_filter(debt), doc! {"$inc": {PARENT_FENCE: 1_i64}})
                .session(&mut *session)
                .await?;
            if fenced.matched_count != 1 {
                return Err(WriterError::Superseded);
            }
            finalize_retired_credential_custody(
                session,
                database,
                debt,
                debt.credential_issuance_authority.as_ref(),
            )
            .await?;
        }
    }
    Ok(())
}

pub(super) fn parent_filter(debt: &DebtCandidate) -> Document {
    doc! {"_id": &debt.sandbox_id, "owner": debt.owner_id.as_str()}
}

/// Whether the owning Sandbox's exact retirement seal names this debt. A
/// parent without a seal never qualifies another lifecycle's credential debt.
pub(super) fn sealed(parent: Option<&Document>, debt: &DebtCandidate) -> bool {
    parent.is_some_and(|parent| {
        Seal::read_snapshot(parent)
            .is_ok_and(|(_, _, seal)| seal.authorizes_credential_debt(parent, debt))
    })
}

/// A supplemental debt is payable only while its parent's original seal names
/// its exact key. Discovery and the exact claimed row both check this before
/// any provider request.
pub(super) async fn unlinked_supplement(
    rows: &mongodb::Collection<Document>,
    row: &Document,
    debt: &DebtCandidate,
) -> Result<bool, WriterError> {
    if !row.contains_key(SUPPLEMENT) {
        return Ok(false);
    }
    let parent = rows
        .client()
        .database(&rows.namespace().db)
        .collection::<Document>("sandboxes")
        .find_one(parent_filter(debt))
        .await?;
    Ok(!sealed(parent.as_ref(), debt))
}
