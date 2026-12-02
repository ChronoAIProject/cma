//! Settle a retirement-linked credential debt together with its exact local
//! custody in one transaction. A revoked credential's local material never
//! outlives its settlement, and a failed local delete leaves the debt owed.

use super::*;
use crate::store::{
    account_erasure::retirement_deferral::SUPPLEMENT,
    finalize_retired_credential_custody,
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, transient_retry_delay, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
    sandbox_transactions::atomic_retire::Seal,
    transaction_terminal::GuardedTerminal as _,
};
use mongodb::{ClientSession, Database};

/// Sealed lineage that binds a credential debt to its retirement's custody.
/// Both join the exact effect predicate, so absence stays absent on history.
pub(super) const LINEAGE_FIELDS: [&str; 2] = [CREDENTIAL_ISSUANCE_AUTHORITY, SUPPLEMENT];

/// Every credential settlement takes the transactional path. Its local custody
/// is finalized when the row carries sealed lineage or its parent's exact
/// retirement seal authorizes it, as an inherited row without lineage is.
pub(super) fn credential(effect: &Document) -> bool {
    effect.get_str("kind").ok() == Some(CompensationDebtKind::CredentialRevoke.as_str())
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
        let client = self.rows.client();
        let database = client.database(&self.rows.namespace().db);
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
            let retry = attempt + 1 < TRANSACTION_ATTEMPTS;
            let mut session = client.start_session().await?;
            start_transaction(&mut session).await?;
            let staged = stage(&self.rows, &mut session, &database, &filter, &update).await;
            match staged {
                Ok(true) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(WriteDisposition::Applied(SETTLED)),
                    CommitOutcome::Retry(_) if retry => continue,
                    CommitOutcome::Unknown(error) => {
                        return if self.settled_exactly(claim, &evidence).await? {
                            Ok(WriteDisposition::Applied(SETTLED))
                        } else {
                            Err(error.into())
                        };
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        return Err(error.into())
                    }
                },
                outcome => {
                    session.abort_guarded().await?;
                    match outcome {
                        Ok(_) | Err(WriterError::Superseded) => {
                            return Ok(WriteDisposition::Superseded)
                        }
                        Err(WriterError::Mongo(error)) if retry && is_transient(&error) => {}
                        Err(error) => return Err(error),
                    }
                }
            }
        }
        Err(WriterError::Invalid("custody settlement attempts"))
    }

    async fn settled_exactly(
        &self,
        claim: &ClaimToken,
        evidence: &str,
    ) -> Result<bool, WriterError> {
        let settled = self
            .rows
            .find_one(doc! {
                "_id": &claim.debt_key, "status": SETTLED.as_str(),
                "claim_revision": signed(claim.revision)?, "claim": {"$exists": false},
                "settlement.evidence_id": evidence,
            })
            .projection(doc! {"_id": 1})
            .await?;
        Ok(settled.is_some())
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
    let authority = decode_sealed_credential_authority(&row)?;
    let lineage = LINEAGE_FIELDS.iter().any(|field| row.contains_key(field));
    if lineage || sealed_by_parent(session, database, &debt).await? {
        finalize_retired_credential_custody(session, database, &debt, authority.as_ref()).await?;
    }
    let changed = rows
        .update_one(filter.clone(), update.clone())
        .session(&mut *session)
        .await?;
    Ok(changed.matched_count == 1)
}

/// Whether the owning Sandbox's exact retirement seal names this debt. A
/// parent without a seal never qualifies another lifecycle's credential debt.
async fn sealed_by_parent(
    session: &mut ClientSession,
    database: &Database,
    debt: &DebtCandidate,
) -> Result<bool, WriterError> {
    let parent = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": &debt.sandbox_id, "owner": debt.owner_id.as_str()})
        .session(&mut *session)
        .await?;
    Ok(parent.is_some_and(|parent| {
        Seal::read_snapshot(&parent)
            .is_ok_and(|(_, _, seal)| seal.authorizes_credential_debt(&parent, debt))
    }))
}
