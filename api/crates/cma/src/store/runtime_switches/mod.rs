//! Mongo persistence for the runtime settings aggregate and its immutable receipts.

use std::time::{Duration, Instant};

use cma_am_mongo_primitives::transactions::{
    commit_with, is_confirmed_body_retry, CommitFailure, CommitOperation, CommitResolution,
};
use cma_runtime_policy::Revision;
use futures_util::TryStreamExt;
use layer2_core::runtime_switches::{
    AuthorizedChange, ChangeId, ChangeReceipt, ChangeResult, ConfirmedSwitches, RuntimeSwitchStore,
    StoredSwitches, SwitchFailure,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    error::Error as MongoError,
    options::{CollectionOptions, ReadConcern, ReadPreference, SelectionCriteria, WriteConcern},
    ClientSession, Collection, Database,
};
use uuid::Uuid;

use super::transaction_terminal::{kill_session, GuardedTerminal as _, KillOnDrop};

#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "runtime composition is provided by the dependent refresh slice"
    )
)]
mod projection;
mod rows;
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "V2 authority wiring is part of the adoption slice"
    )
)]
mod rows_v2;
pub(in crate::store) mod schema;
pub(in crate::store) mod schema_v2;
mod seed;
// Composition of the background projector belongs to the refresh slice.
#[cfg_attr(not(test), allow(unused_imports))]
pub(crate) use projection::RuntimeSwitchActivityProjection;
pub(crate) use seed::SeedPlan;

const ATTEMPTS: usize = 4;
const RECEIPT_CONFIRMATION_BUDGET: Duration = Duration::from_secs(1);
const RECEIPT_CONFIRMATION_INTERVAL: Duration = Duration::from_millis(25);

pub(crate) struct MongoRuntimeSwitchStore {
    database: Database,
    settings: Collection<Document>,
    changes: Collection<Document>,
}

impl MongoRuntimeSwitchStore {
    /// Activation checks the explicit migration's postconditions without DDL.
    pub(crate) async fn connect(database: Database) -> Result<Self, SwitchFailure> {
        super::sandbox_mongo::require_transaction_topology(&database)
            .await
            .map_err(|_| SwitchFailure::Unavailable)?;
        match schema_v2::pending(&database).await {
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(error, "runtime switch storage failed activation checks");
                return Err(SwitchFailure::Malformed);
            }
        }
        Ok(Self::new(database))
    }

    fn new(database: Database) -> Self {
        let options = CollectionOptions::builder()
            .read_concern(ReadConcern::majority())
            .write_concern(WriteConcern::majority())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .build();
        Self {
            settings: database.collection_with_options(schema::SETTINGS, options.clone()),
            changes: database.collection_with_options(schema::CHANGES, options),
            database,
        }
    }

    async fn fetch_receipt(
        &self,
        id: ChangeId,
    ) -> Result<Option<(String, ChangeReceipt)>, SwitchFailure> {
        self.changes
            .find_one(doc! {"_id": rows::operation_key(id)})
            .await
            .map_err(|error| unavailable("receipt_read", &error))?
            .map(rows::receipt)
            .transpose()
    }

    async fn confirm(&self, id: ChangeId, digest: &str) -> Result<ChangeResult, SwitchFailure> {
        // A primary majority read can briefly miss an applied transaction
        // whose commit acknowledgment failed. Retry only the receipt read.
        let confirmation = tokio::time::timeout(RECEIPT_CONFIRMATION_BUDGET, async {
            loop {
                match self.fetch_receipt(id).await {
                    Ok(Some(row)) => return replay(row, digest),
                    Ok(None) | Err(SwitchFailure::Unavailable) => {
                        tokio::time::sleep(RECEIPT_CONFIRMATION_INTERVAL).await;
                    }
                    Err(error) => {
                        tracing::warn!(%error, "runtime switch uncertain commit receipt could not be validated");
                        return Err(SwitchFailure::Unknown(id));
                    }
                }
            }
        }).await;
        confirmation.unwrap_or(Err(SwitchFailure::Unknown(id)))
    }

    async fn resolve_commit(
        &self,
        session: &ClientSession,
        id: ChangeId,
        digest: &str,
    ) -> Result<ChangeResult, SwitchFailure> {
        // The commit RPC's guard has already finished, but the server may
        // still hold transaction locks while this request polls for a receipt.
        let cleanup = KillOnDrop::arm(session);
        let outcome = self.confirm(id, digest).await;
        if matches!(outcome, Err(SwitchFailure::Unknown(_))) {
            // A commit request can fail before it reaches Mongo. End this
            // session while it is still checked out to release any open
            // transaction. The outcome is still unknown to the caller.
            let client = session.client();
            let end_session = kill_session(&client, session.id());
            match tokio::time::timeout(RECEIPT_CONFIRMATION_BUDGET, end_session).await {
                Ok(Ok(())) => cleanup.disarm(),
                Ok(Err(error)) => {
                    unavailable("uncertain_session_cleanup", &error);
                }
                Err(_) => tracing::warn!("runtime switch uncertain transaction cleanup timed out"),
            }
        } else {
            cleanup.disarm();
        }
        outcome
    }

    async fn change_in_session(
        &self,
        session: &mut ClientSession,
        change: &AuthorizedChange,
        digest: &str,
        started: Instant,
    ) -> Result<Option<ChangeResult>, AttemptFailure> {
        let id = change.command().id();
        if let Some(row) = self
            .changes
            .find_one(doc! {"_id": rows::operation_key(id)})
            .session(&mut *session)
            .await?
        {
            rows::receipt(row)?;
            return Ok(None);
        }
        let Some(row) = self
            .settings
            .find_one(doc! {"_id": rows::SINGLETON})
            .session(&mut *session)
            .await?
        else {
            return Err(SwitchFailure::Uninitialized.into());
        };
        let (stored, receipt) =
            change.apply(rows::stored(row)?, DateTime::now().timestamp_millis())?;
        let snapshot = stored.snapshot().map_err(|_| SwitchFailure::Malformed)?;
        let policy = rows::policy_document(&stored, &receipt)?;
        let audit = rows::receipt_document(&receipt, digest)?;
        let result = self.settings.replace_one(
            doc! {"_id": rows::SINGLETON, "epoch": id.epoch.to_string(), "revision": change.command().expected_revision.get()},
            policy,
        ).session(&mut *session).await?;
        if result.matched_count != 1 {
            return Err(SwitchFailure::VersionConflict.into());
        }
        self.changes.insert_one(audit).session(session).await?;
        Ok(Some(ChangeResult {
            receipt,
            installation: Some(ConfirmedSwitches {
                snapshot,
                observed_since: started,
            }),
        }))
    }
}

#[async_trait::async_trait]
impl RuntimeSwitchStore for MongoRuntimeSwitchStore {
    async fn read(&self) -> Result<StoredSwitches, SwitchFailure> {
        let document = self
            .settings
            .find_one(doc! {"_id": rows::SINGLETON})
            .await
            .map_err(|error| unavailable("policy_read", &error))?
            .ok_or(SwitchFailure::Uninitialized)?;
        rows::stored(document)
    }

    async fn change(&self, change: AuthorizedChange) -> Result<ChangeResult, SwitchFailure> {
        let id = change.command().id();
        let digest = change.request_digest()?;
        let mut session = self
            .database
            .client()
            .start_session()
            .await
            .map_err(|error| unavailable("session_start", &error))?;
        for attempt in 0..ATTEMPTS {
            let started = Instant::now();
            session
                .start_transaction()
                .read_concern(ReadConcern::snapshot())
                .write_concern(WriteConcern::majority())
                .await
                .map_err(|error| unavailable("transaction_start", &error))?;
            let pending = match self
                .change_in_session(&mut session, &change, &digest, started)
                .await
            {
                Ok(Some(pending)) => pending,
                Ok(None) => {
                    abort(&mut session).await;
                    return self.confirm(id, &digest).await;
                }
                Err(error) => {
                    abort(&mut session).await;
                    match error {
                        AttemptFailure::Domain(error) => return Err(error),
                        AttemptFailure::Driver(error)
                            if is_confirmed_body_retry(&error) && attempt + 1 < ATTEMPTS =>
                        {
                            retry(attempt).await;
                            continue;
                        }
                        AttemptFailure::Driver(error) => {
                            return Err(unavailable("transaction_body", &error))
                        }
                    }
                }
            };
            match commit_with(&mut PolicyCommit(&mut session)).await {
                CommitResolution::Committed => return Ok(pending),
                CommitResolution::Retry(_) if attempt + 1 < ATTEMPTS => retry(attempt).await,
                CommitResolution::Retry(error) => {
                    return Err(unavailable("transaction_retry_exhausted", &error))
                }
                CommitResolution::Unknown(error) | CommitResolution::Failed(error) => {
                    tracing::warn!(
                        driver_code = super::member_write_diagnostics::driver_code(&error),
                        "runtime switch commit awaiting receipt confirmation"
                    );
                    let mut confirmed = self.resolve_commit(&session, id, &digest).await?;
                    let observed_since = Instant::now();
                    match self
                        .read()
                        .await
                        .and_then(|value| value.snapshot().map_err(|_| SwitchFailure::Malformed))
                    {
                        Ok(snapshot) => {
                            confirmed.installation = Some(ConfirmedSwitches {
                                snapshot,
                                observed_since,
                            })
                        }
                        Err(error) => {
                            tracing::warn!(%error, "confirmed change will be installed by a subsequent refresh")
                        }
                    }
                    return Ok(confirmed);
                }
            }
        }
        unreachable!("transaction loop resolves its final attempt")
    }

    async fn receipt(&self, id: ChangeId) -> Result<Option<ChangeReceipt>, SwitchFailure> {
        Ok(self.fetch_receipt(id).await?.map(|(_, receipt)| receipt))
    }

    async fn history(
        &self,
        epoch: Uuid,
        after: Revision,
        limit: u32,
    ) -> Result<Vec<ChangeReceipt>, SwitchFailure> {
        let cursor = self
            .changes
            .find(doc! {"epoch": epoch.to_string(), "revision": {"$gt": after.get()}})
            .sort(doc! {"revision": 1})
            .limit(i64::from(limit))
            .await
            .map_err(|error| unavailable("history_read", &error))?;
        let rows: Vec<Document> = cursor
            .try_collect()
            .await
            .map_err(|error| unavailable("history_cursor", &error))?;
        rows.into_iter()
            .map(|row| rows::receipt(row).map(|(_, receipt)| receipt))
            .collect()
    }
}

#[derive(thiserror::Error, Debug)]
enum AttemptFailure {
    #[error(transparent)]
    Domain(#[from] SwitchFailure),
    #[error(transparent)]
    Driver(#[from] MongoError),
}

struct PolicyCommit<'a>(&'a mut ClientSession);

impl CommitOperation for PolicyCommit<'_> {
    type Error = MongoError;

    async fn commit(&mut self) -> Result<(), CommitFailure<Self::Error>> {
        self.0.commit_guarded().await.map_err(CommitFailure::from)
    }
}

fn replay(
    (original, receipt): (String, ChangeReceipt),
    digest: &str,
) -> Result<ChangeResult, SwitchFailure> {
    if original != digest {
        return Err(SwitchFailure::OperationConflict);
    }
    Ok(ChangeResult {
        receipt,
        installation: None,
    })
}

async fn abort(session: &mut ClientSession) {
    if let Err(error) = session.abort_guarded().await {
        unavailable("transaction_abort", &error);
    }
}

async fn retry(attempt: usize) {
    tracing::debug!(
        attempt,
        "retrying runtime switch transaction after confirmed precommit failure"
    );
    tokio::time::sleep(super::sandbox_mongo::transient_retry_delay(attempt)).await;
}

pub(super) fn unavailable(phase: &'static str, error: &MongoError) -> SwitchFailure {
    tracing::warn!(
        phase,
        driver_code = super::member_write_diagnostics::driver_code(error),
        "runtime switch Mongo operation unavailable"
    );
    SwitchFailure::Unavailable
}

#[cfg(test)]
mod mongo_tests;
