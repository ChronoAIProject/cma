//! Usage metering across the existing Sandbox save and retained readback.

use crate::{
    sandbox_usage::{Observation, SandboxUsage, UsageEvent},
    usage_store_rules::{
        usage_save_commit, usage_save_disposition, usage_saved_parent, usage_saved_revision,
        SavedUsageParent, UsageCommitAction, UsageRecordMode, UsageSaveStage,
    },
};
use cma_kit_mongo::{transactions::CommitResolution, unsigned};
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession, Collection,
};

use super::usage_persistence::{UsagePersistence, UsageWriteError};

pub enum UsageSaveFailure<E> {
    Driver(Error),
    Domain(E),
}

#[async_trait::async_trait]
pub trait UsageSavePort: Sync {
    type DomainError: Send;

    async fn open(&self) -> mongodb::error::Result<ClientSession>;
    async fn start(&self, session: &mut ClientSession) -> mongodb::error::Result<()>;
    async fn apply(
        &self,
        session: &mut ClientSession,
    ) -> Result<(), UsageSaveFailure<Self::DomainError>>;
    async fn abort(&self, session: &mut ClientSession);
    async fn commit(&self, session: &mut ClientSession) -> CommitResolution<Error>;
    fn transient(&self, error: &Error) -> bool;
    fn driver_error(&self, error: Error) -> Self::DomainError;
    fn exhausted(&self) -> Self::DomainError;
}

// formal: core — Apply the verified retry and abort decisions to the existing MongoDB transaction and commit outcomes. | usage_save_disposition
pub async fn save_with_usage<P: UsageSavePort>(
    port: &P,
    attempts: usize,
) -> Result<(), P::DomainError> {
    for _ in 0..attempts {
        let mut session = match port.open().await {
            Ok(session) => session,
            Err(error) => {
                if usage_save_disposition(UsageSaveStage::Open, port.transient(&error)).retry {
                    continue;
                }
                return Err(port.driver_error(error));
            }
        };
        if let Err(error) = port.start(&mut session).await {
            if usage_save_disposition(UsageSaveStage::Open, port.transient(&error)).retry {
                continue;
            }
            return Err(port.driver_error(error));
        }
        match port.apply(&mut session).await {
            Ok(()) => {}
            Err(UsageSaveFailure::Driver(error)) => {
                let disposition =
                    usage_save_disposition(UsageSaveStage::Apply, port.transient(&error));
                if disposition.abort {
                    port.abort(&mut session).await;
                }
                if disposition.retry {
                    continue;
                }
                return Err(port.driver_error(error));
            }
            Err(UsageSaveFailure::Domain(error)) => {
                if usage_save_disposition(UsageSaveStage::Apply, false).abort {
                    port.abort(&mut session).await;
                }
                return Err(error);
            }
        }
        match usage_save_commit(port.commit(&mut session).await) {
            UsageCommitAction::ReturnSuccess => return Ok(()),
            UsageCommitAction::Retry => continue,
            UsageCommitAction::ReturnError(error) => return Err(port.driver_error(error)),
        }
    }
    Err(port.exhausted())
}

pub trait SavedUsageSource: Sync {
    type Sandbox: Send + Sync;
    type DecodeError: Send;

    fn decode(&self, document: &Document) -> Result<Self::Sandbox, Self::DecodeError>;
    fn observed<'a>(&self, sandbox: &'a Self::Sandbox) -> Observation<'a>;
    fn updated_at<'a>(&self, sandbox: &'a Self::Sandbox) -> &'a str;
}

pub enum SavedUsageError<E> {
    MissingParent,
    Decode(E),
    Ledger(UsageWriteError),
}

pub struct SavedUsageRecord<Sandbox> {
    pub sandbox: Sandbox,
    pub state: SandboxUsage,
    pub event: UsageEvent,
}

// formal: no decision — Borrow the exact saved parent revision, owner and creation timestamp.
fn parent<'a>(sandbox: &Observation<'a>) -> SavedUsageParent<'a> {
    SavedUsageParent {
        revision: sandbox.revision,
        owner: sandbox.owner.as_str(),
        created_at: sandbox.created_at,
    }
}

impl UsagePersistence<'_> {
    // formal: core — Skip custody-only revisions and verify the actual persisted parent before recording its observed timestamp in the same session. | usage_saved_parent
    pub async fn record_saved_usage<P: SavedUsageSource>(
        &self,
        sandboxes: &Collection<Document>,
        session: &mut ClientSession,
        expected: &Observation<'_>,
        prior_revision: u64,
        source: &P,
    ) -> Result<Option<SavedUsageRecord<P::Sandbox>>, SavedUsageError<P::DecodeError>> {
        if !usage_saved_revision(expected.revision, prior_revision) {
            return Ok(None);
        }
        let document = sandboxes
            .find_one(doc! {"_id":expected.id.as_str()})
            .session(&mut *session)
            .await
            .map_err(|error| SavedUsageError::Ledger(UsageWriteError::Driver(error)))?
            .ok_or(SavedUsageError::MissingParent)?;
        let persisted = source.decode(&document).map_err(SavedUsageError::Decode)?;
        let observed = source.observed(&persisted);
        if !usage_saved_parent(&parent(expected), &parent(&observed)) {
            return Err(SavedUsageError::Ledger(UsageWriteError::IdentityMismatch));
        }
        let seq = document.get_i64("last_seq").map_err(|error| {
            SavedUsageError::Ledger(UsageWriteError::Corrupt(error.to_string()))
        })?;
        let seq = unsigned(seq, "sandbox sequence")
            .map_err(|error| SavedUsageError::Ledger(UsageWriteError::Corrupt(error)))?;
        let record = self
            .record(
                session,
                &observed,
                seq,
                source.updated_at(&persisted),
                (seq, prior_revision),
                || UsageRecordMode::Lifecycle,
                None,
            )
            .await
            .map_err(SavedUsageError::Ledger)?;
        Ok(record.map(|(state, event)| SavedUsageRecord {
            sandbox: persisted,
            state,
            event,
        }))
    }
}
