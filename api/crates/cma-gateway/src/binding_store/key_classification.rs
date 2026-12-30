//! A unique-document linearizable barrier precedes any negative history lookup.
use super::{binding_driver_error, require_unique_index};
use crate::rules::binding_key_rules::{fresh_session, history_barrier, key_read_outcome, KeyRead};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::{ReadConcern, ReadPreference, SelectionCriteria},
    Client, ClientSession, Collection,
};
use std::time::Duration;

pub struct BindingKeyReader<'a> {
    client: &'a Client,
    records: &'a Collection<Document>,
    unique_index_verified: bool,
}

impl<'a> BindingKeyReader<'a> {
    // formal: no decision — Keep the supplied MongoDB handles and startup index result.
    pub fn new(
        client: &'a Client,
        records: &'a Collection<Document>,
        unique_index_verified: bool,
    ) -> Self {
        Self {
            client,
            records,
            unique_index_verified,
        }
    }

    /// Check the stored current and historical key fields without taking a worker-classification barrier.
    // Proof open — Prove correspondence of the supplied key to both BSON filter arms and the MongoDB presence result.
    pub async fn contains(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        Ok(self
            .records
            .find_one(doc! {"$or": [{"record.key_sha256": hash}, {"key_history": hash}]})
            .await
            .map_err(binding_driver_error)?
            .is_some())
    }

    /// Return the stored row for an exactly matching live key after startup verified uniqueness.
    // Proof open — Prove correspondence of the supplied key and the nonretired test to the exact BSON filter.
    pub async fn find_live(&self, hash: &str) -> Result<Option<Document>, SandboxStoreError> {
        require_unique_index(self.unique_index_verified)?;
        self.records
            .find_one(doc! {"record.key_sha256": hash, "record.state.status": {"$ne": "retired"}})
            .await
            .map_err(binding_driver_error)
    }

    /// Classify a worker key using one bounded causal session for the barrier and the history read.
    // Proof open — The Tokio timeout, barrier selection and final read still need exact correspondence.
    pub async fn classify(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        tokio::time::timeout(Duration::from_millis(900), async {
            match self.current_or_barrier(hash).await? {
                CurrentOrBarrier::Known => Ok(true),
                CurrentOrBarrier::History(history) => history.read().await,
            }
        })
        .await
        .map_err(|_| {
            SandboxStoreError::Unavailable("worker key classification deadline exceeded".into())
        })?
    }

    /// Observe the current key or obtain a history read tied to this collection and key.
    // Proof open — Prove the fresh-session check, exact filter and projection, and precedence after the linearizable read.
    #[doc(hidden)]
    pub async fn current_or_barrier<'read>(
        &'read self,
        hash: &'read str,
    ) -> Result<CurrentOrBarrier<'read>, SandboxStoreError> {
        require_unique_index(self.unique_index_verified)?;
        // New logical sessions have no operationTime. Reusing a session could add
        // afterClusterTime to a linearizable read, which Mongo does not support.
        let mut session = self
            .client
            .start_session()
            .causal_consistency(true)
            .await
            .map_err(binding_driver_error)?;
        fresh_session(session.operation_time().is_some())
            .map_err(|reason| SandboxStoreError::Unavailable(reason.into()))?;
        // record.key_sha256 has a UNIQUE index. A non-unique $or/history filter must
        // not be used as this barrier: Mongo's linearizable guarantee is restricted
        // to a filter that uniquely identifies one document, including its absence.
        let current = self
            .records
            .find_one(doc! {"record.key_sha256": hash})
            .read_concern(ReadConcern::linearizable())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .max_time(Duration::from_millis(750))
            .projection(doc! {"_id": 1})
            .session(&mut session)
            .await
            .map_err(binding_driver_error)?;
        match key_read_outcome(current.is_some(), session.operation_time().is_some()) {
            KeyRead::Known => Ok(CurrentOrBarrier::Known),
            KeyRead::History => Ok(CurrentOrBarrier::History(BindingKeyHistory {
                records: self.records,
                hash,
                session: Box::new(session),
            })),
            KeyRead::Refuse(reason) => Err(SandboxStoreError::Unavailable(reason.into())),
        }
    }
}

#[doc(hidden)]
pub enum CurrentOrBarrier<'a> {
    Known,
    History(BindingKeyHistory<'a>),
}

#[doc(hidden)]
pub struct BindingKeyHistory<'a> {
    records: &'a Collection<Document>,
    hash: &'a str,
    session: Box<ClientSession>,
}

impl BindingKeyHistory<'_> {
    // formal: no decision — Observe the driver's timestamp from the original barrier session.
    pub fn operation_time(&self) -> Option<Timestamp> {
        self.session.operation_time()
    }

    // Proof open — Prove exact key and projection correspondence and preserve the original causally consistent session.
    pub async fn read(mut self) -> Result<bool, SandboxStoreError> {
        require_history_barrier(&self.session)?;
        // mongodb 3.9.1 carries the first response's operationTime in this same
        // causal session as readConcern.afterClusterTime. Majority history reads
        // cannot precede the linearizable barrier or acknowledged prior rotations.
        // This path performs no transaction and creates no record or extra ledger.
        Ok(self
            .records
            .find_one(doc! {"key_history": self.hash})
            .read_concern(ReadConcern::majority())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .max_time(Duration::from_millis(750))
            .projection(doc! {"_id": 1})
            .session(&mut *self.session)
            .await
            .map_err(binding_driver_error)?
            .is_some())
    }
}

// Proof open — Prove the exact history refusal after observing the driver's operationTime.
#[doc(hidden)]
pub fn require_history_barrier(session: &ClientSession) -> Result<(), SandboxStoreError> {
    history_barrier(session.operation_time().is_some())
        .map_err(|reason| SandboxStoreError::Unavailable(reason.into()))
}
