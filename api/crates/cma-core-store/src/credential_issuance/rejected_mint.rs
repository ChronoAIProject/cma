//! Keep the key of a refused mint on its issuance until the key is revoked.

use std::future::Future;

use cma_kit_mongo::{retry::transient_retry_delay, transactions::is_transient};
use layer2_core::{SandboxId, SubjectId};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    options::ReadConcern,
    Client, ClientSession, Collection,
};
use serde::de::DeserializeOwned;

use super::{
    record::{corrupt, decode, unavailable, validate, IssuanceWriteError},
    rejected_mint_rules::{
        late_key_free, late_key_next, late_key_recorded, rejected_mint_bound,
        rejected_mint_custody, LateKeyEnd, LateKeyNext, MintCustody, MintedCredential,
    },
    CredentialCustodyError, CredentialIssuance, IssuanceIdentity,
};
use crate::{
    retired_credentials::identity::{credential_id, ProviderKeyCheck},
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        GuardedTerminal as _,
    },
    DOCUMENT_SCHEMA_VERSION,
};

/// The key of a refused mint, kept beside the record of its issuance.
pub const LATE_KEY: &str = "late_provider_key_id";

/// What a mint returned although its issuance refused the result.
#[derive(Debug, Clone, Copy)]
pub struct RefusedMint<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub generation: u64,
    /// Whether the platform issued the credential itself.
    pub managed: bool,
    pub key: &'a str,
    pub connection: Option<&'a str>,
}

/// The revocation queue that a retiring Sandbox has sealed.
pub trait LateKeyQueue: Sync {
    /// Queue the key in the transaction that keeps it. A refusal aborts both.
    fn queue(
        &self,
        issuance: &CredentialIssuance,
        mint: &RefusedMint<'_>,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool, IssuanceWriteError>> + Send;
}

/// The rows of refused mints, with `C` as the stored credential.
pub struct RefusedMints<'a, C: Send + Sync, Q> {
    pub client: &'a Client,
    pub sandboxes: &'a Collection<Document>,
    pub intents: &'a Collection<Document>,
    pub credentials: &'a Collection<C>,
    pub valid_key: ProviderKeyCheck,
    pub queue: Q,
}

type KeepEnd = LateKeyEnd<Document, CredentialCustodyError, Error>;

impl<C: DeserializeOwned + Send + Sync, Q: LateKeyQueue> RefusedMints<'_, C, Q> {
    /// Hand the key to the queue, or prove that it may be revoked at once.
    // formal: core — Accept only the result of this request, and keep the first error unless a snapshot still proves the key unaccepted. | MongoDB driver | A key that could not be stored gets the existing inline revocation only after one durable snapshot proved no acceptance. | credential_issuance::rejected_mint_rules::rejected_mint_bound
    pub async fn prepare(
        &self,
        intent: &CredentialIssuance,
        mint: &RefusedMint<'_>,
    ) -> Result<(), CredentialCustodyError> {
        validate(intent)?;
        if !rejected_mint_bound(MintedCredential {
            prepared: matches!(intent.identity, IssuanceIdentity::Prepared { .. }),
            state: intent.state,
            sandboxes: (intent.sandbox_id.as_str(), mint.sandbox.as_str()),
            owners: (intent.owner.as_str(), mint.owner.as_str()),
            generations: (intent.generation, mint.generation),
            managed: mint.managed,
            key_valid: (self.valid_key)(mint.key),
        }) {
            return Err(corrupt());
        }
        let Err(error) = self.keep(intent, mint).await else {
            return Ok(());
        };
        let mut snapshot = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        if self
            .unaccepted(intent, mint.key, &mut snapshot)
            .await?
            .is_none()
        {
            return Err(error);
        }
        tracing::warn!(sandbox_id = %intent.sandbox_id, operation_id = %intent.operation_id, error = %error,
            "late credential handoff failed; attempting inline revocation after custody verification");
        Ok(())
    }

    /// Keep the key in a bounded number of transactions.
    // formal: core — Repeat only a try that wrote nothing, and read an unknown commit. | MongoDB driver and Tokio | The marker and the queued key commit together, so the marker alone proves both. | credential_issuance::rejected_mint_rules::late_key_next
    async fn keep(
        &self,
        intent: &CredentialIssuance,
        mint: &RefusedMint<'_>,
    ) -> Result<(), CredentialCustodyError> {
        let mut tried = 0;
        loop {
            match late_key_next(self.attempt(intent, mint).await) {
                LateKeyNext::Settled => return Ok(()),
                LateKeyNext::Again(error) => {
                    tried += 1;
                    if tried == TRANSACTION_ATTEMPTS {
                        return Err(unavailable(error));
                    }
                    tokio::time::sleep(transient_retry_delay(tried)).await;
                }
                LateKeyNext::Refused(error) => return Err(error),
                LateKeyNext::Read { error, issuance } => {
                    return self
                        .intents
                        .find_one(kept_key_filter(issuance, mint.key))
                        .read_concern(ReadConcern::majority())
                        .await
                        .map_err(unavailable)?
                        .map(|_| ())
                        .ok_or_else(|| unavailable(error));
                }
                LateKeyNext::Unavailable(error) => return Err(unavailable(error)),
            }
        }
    }

    /// Run one transaction and name its end.
    // formal: blocked — Open a transaction, write the key and send one commit. | Awaited MongoDB driver | rejected_mint_rules::late_key_next decides what follows each end; a try without a commit is aborted before its end is named. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::rejected_late_mint_revokes_once_and_leaves_no_active_key
    async fn attempt(&self, intent: &CredentialIssuance, mint: &RefusedMint<'_>) -> KeepEnd {
        let mut session = match self.client.start_session().await {
            Ok(session) => session,
            Err(error) => {
                return LateKeyEnd::Driver {
                    transient: false,
                    error,
                }
            }
        };
        if let Err(error) = start_transaction(&mut session).await {
            return failed_before_commit(error.into());
        }
        match self.stage(intent, mint, &mut session).await {
            Ok(Some(issuance)) => LateKeyEnd::Sent {
                outcome: commit_transaction(&mut session).await,
                issuance,
            },
            Ok(None) => match session.abort_guarded().await {
                Ok(()) => LateKeyEnd::NoQueue,
                Err(error) => LateKeyEnd::Driver {
                    transient: false,
                    error,
                },
            },
            Err(error) => {
                let _ = session.abort_guarded().await;
                failed_before_commit(error)
            }
        }
    }

    /// Write the key on the unaccepted issuance and queue it. Return the filter of that issuance.
    // formal: core — Read the retiring Sandbox and the issuance, write the key on one row and queue it. | MongoDB driver | Without a retiring Sandbox no seal can own the key, so nothing is written. | credential_issuance::rejected_mint_rules::late_key_recorded
    async fn stage(
        &self,
        intent: &CredentialIssuance,
        mint: &RefusedMint<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<Document>, IssuanceWriteError> {
        let retiring = self
            .sandboxes
            .find_one(retiring_filter(intent))
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await?;
        if retiring.is_none() {
            return Ok(None);
        }
        let (record, retained) = self
            .unaccepted(intent, mint.key, session)
            .await?
            .ok_or_else(corrupt)?;
        let issuance = issuance_filter(intent, record);
        let updated = self
            .intents
            .update_one(
                free_key_filter(issuance.clone(), mint.key),
                doc! { "$set": { (LATE_KEY): mint.key } },
            )
            .session(&mut *session)
            .await?;
        if !late_key_recorded(updated.matched_count) {
            return Err(corrupt().into());
        }
        if !self.queue.queue(&retained, mint, session).await? {
            return Err(corrupt().into());
        }
        Ok(Some(issuance))
    }

    /// Read the issuance with its stored record while no credential of its generation is stored.
    // formal: core — Read the issuance first and its credential only if the issuance still stands. | MongoDB driver | late_key_free keeps a row with another late key out before its record is read. | credential_issuance::rejected_mint_rules::rejected_mint_custody
    async fn unaccepted(
        &self,
        intent: &CredentialIssuance,
        key: &str,
        session: &mut ClientSession,
    ) -> Result<Option<(Document, CredentialIssuance)>, IssuanceWriteError> {
        let row = self
            .intents
            .find_one(doc! { "_id": intent.sandbox_id.as_str() })
            .session(&mut *session)
            .await?;
        let Some(row) = row.filter(|row| late_key_open(row, key)) else {
            return Ok(None);
        };
        let record = row.get_document("record").map_err(|_| corrupt())?.clone();
        let retained = decode(row)?;
        let same = same_issuance(&retained, intent);
        if rejected_mint_custody(same, None) != MintCustody::ReadCredential {
            return Ok(None);
        }
        let stored = self
            .credentials
            .find_one(doc! { "_id": credential_id(&intent.sandbox_id, intent.generation) })
            .session(&mut *session)
            .await?
            .is_some();
        if rejected_mint_custody(same, Some(stored)) != MintCustody::Unaccepted {
            return Ok(None);
        }
        Ok(Some((record, retained)))
    }
}

/// Name the end of a try that sent no commit.
// formal: blocked — Keep the refusal and ask the Kit whether the driver may try again. | MongoDB driver error | The verifier does not see the labels of the error; the test passes each kind. | rejected_mint::a_failure_before_the_commit_keeps_its_kind
pub fn failed_before_commit(error: IssuanceWriteError) -> KeepEnd {
    match error {
        IssuanceWriteError::Custody(error) => LateKeyEnd::Refused(error),
        IssuanceWriteError::Driver(error) => LateKeyEnd::Driver {
            transient: is_transient(&error),
            error,
        },
    }
}

/// Whether the issuance row has room for this late key.
// formal: core — Pass the stored value of the late key as text if it is text. | credential_issuance::rejected_mint_rules::late_key_free
pub fn late_key_open(row: &Document, key: &str) -> bool {
    late_key_free(row.contains_key(LATE_KEY), row.get_str(LATE_KEY).ok(), key)
}

/// Whether the stored issuance is this one. Only its next check may have moved.
// formal: blocked — Compare every field of two issuances except the time of the next check. | Derived PartialEq on library strings | The comparison itself is derived; the test changes each field alone. | rejected_mint::only_the_next_check_of_an_issuance_may_move
pub fn same_issuance(retained: &CredentialIssuance, intent: &CredentialIssuance) -> bool {
    let mut original = intent.clone();
    original.next_check_at.clone_from(&retained.next_check_at);
    *retained == original
}

// formal: blocked — Select the Sandbox of an issuance only while it retires or after it retired. | MongoDB filter | MongoDB compares the stored owner and status; the test fixes the whole filter. | rejected_mint::the_rows_of_a_late_key_are_selected_exactly
pub fn retiring_filter(intent: &CredentialIssuance) -> Document {
    doc! {
        "_id": intent.sandbox_id.as_str(),
        "owner": intent.owner.as_str(),
        "status": { "$in": ["retiring", "retired"] },
    }
}

// formal: blocked — Select the issuance of a Sandbox with exactly this stored record. | MongoDB filter | MongoDB compares the whole record as one value; the test fixes the filter with a text that looks like a field. | rejected_mint::the_rows_of_a_late_key_are_selected_exactly
pub fn issuance_filter(intent: &CredentialIssuance, record: Document) -> Document {
    doc! {
        "_id": intent.sandbox_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "$expr": { "$eq": ["$record", { "$literal": record }] },
    }
}

// formal: blocked — Require exactly this late key as one value. | MongoDB filter | MongoDB compares one value and never looks into a list; the test fixes the filter. | rejected_mint::the_rows_of_a_late_key_are_selected_exactly
fn exact_key(key: &str) -> Document {
    doc! { "$expr": { "$eq": [format!("${LATE_KEY}"), { "$literal": key }] } }
}

// formal: blocked — Select an issuance that holds no late key or exactly this one. | MongoDB filter | MongoDB repeats rejected_mint_rules::late_key_free at the write; the test fixes both branches. | rejected_mint::the_rows_of_a_late_key_are_selected_exactly
pub fn free_key_filter(issuance: Document, key: &str) -> Document {
    doc! { "$and": [
        issuance,
        { "$or": [{ (LATE_KEY): { "$exists": false } }, exact_key(key)] },
    ] }
}

// formal: blocked — Select an issuance that holds exactly this late key. | MongoDB filter | MongoDB compares the record and the key after an unknown commit; the test fixes the filter. | rejected_mint::the_rows_of_a_late_key_are_selected_exactly
pub fn kept_key_filter(issuance: Document, key: &str) -> Document {
    doc! { "$and": [issuance, exact_key(key)] }
}
