//! A unique-document linearizable barrier precedes any negative history lookup.
use super::{binding_driver_error, require_unique_index};
use crate::rules::binding_key_rules::{
    binding_key_barrier_query, binding_key_deadline, binding_key_presence, fresh_session,
    history_barrier, key_read_outcome, live_binding_key, BindingKeyBarrierQuery, BindingKeyRead,
    KeyRead,
};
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
    // formal: core — Read the presence of the exact key in either proved BSON field. | binding_key_rules::binding_key_presence
    pub async fn contains(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        let query = binding_key_presence(hash);
        Ok(self
            .records
            .find_one(doc! {(query.or): [{(query.current.0): query.current.1}, {(query.history.0): query.history.1}]})
            .await
            .map_err(binding_driver_error)?
            .is_some())
    }

    /// Return the stored row for an exactly matching live key after startup verified uniqueness.
    // formal: core — Require the unique index and read the exact current key with the retired-state exclusion. | binding_key_rules::{unique_index, live_binding_key}
    pub async fn find_live(&self, hash: &str) -> Result<Option<Document>, SandboxStoreError> {
        require_unique_index(self.unique_index_verified)?;
        let query = live_binding_key(hash);
        self.records.find_one(doc! {
            (query.current.0): query.current.1,
            (query.state.0): {(query.state.1): query.state.2},
        })
            .await
            .map_err(binding_driver_error)
    }

    /// Classify a worker key using one bounded causal session for the barrier and the history read.
    // formal: core — Apply the classification deadline and use the current or history result authorized by the barrier. | binding_key_rules::{binding_key_deadline, key_read_outcome}
    pub async fn classify(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        let (millis, expired) = binding_key_deadline();
        tokio::time::timeout(Duration::from_millis(millis), async {
            match self.current_or_barrier(hash).await? {
                CurrentOrBarrier::Known => Ok(true),
                CurrentOrBarrier::History(history) => history.read().await,
            }
        })
        .await
        .map_err(|_| SandboxStoreError::Unavailable(expired.into()))?
    }

    /// Observe the current key or obtain a history read tied to this collection and key.
    // formal: core — Observe a fresh causal session, read the exact current key, and apply the proved presence and operation-time precedence. | binding_key_rules::{fresh_session, binding_key_barrier_query, key_read_outcome}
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
        let current = read_barrier_key(
            self.records,
            &mut session,
            binding_key_barrier_query(BindingKeyRead::Current, hash),
        )
        .await?;
        match key_read_outcome(current, session.operation_time().is_some()) {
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

    // formal: core — Apply the proved history query only after observing operation time in the same causal session. | binding_key_rules::{history_barrier, binding_key_barrier_query}
    pub async fn read(mut self) -> Result<bool, SandboxStoreError> {
        require_history_barrier(&self.session)?;
        // mongodb 3.9.1 carries the first response's operationTime in this same
        // causal session as readConcern.afterClusterTime. Majority history reads
        // cannot precede the linearizable barrier or acknowledged prior rotations.
        // This path performs no transaction and creates no record or extra ledger.
        read_barrier_key(
            self.records,
            &mut self.session,
            binding_key_barrier_query(BindingKeyRead::History, self.hash),
        )
        .await
    }
}

// formal: core — Observe the driver's operation time and apply the exact refusal. | binding_key_rules::history_barrier
#[doc(hidden)]
pub fn require_history_barrier(session: &ClientSession) -> Result<(), SandboxStoreError> {
    history_barrier(session.operation_time().is_some())
        .map_err(|reason| SandboxStoreError::Unavailable(reason.into()))
}


// formal: core — Apply the proved key, projection, time limit and read phase in the caller's primary session. | binding_key_rules::binding_key_barrier_query
async fn read_barrier_key(
    records: &Collection<Document>,
    session: &mut ClientSession,
    query: BindingKeyBarrierQuery<'_>,
) -> Result<bool, SandboxStoreError> {
    let concern = match query.read {
        BindingKeyRead::Current => ReadConcern::linearizable(),
        BindingKeyRead::History => ReadConcern::majority(),
    };
    Ok(records
        .find_one(doc! {(query.key.0): query.key.1})
        .read_concern(concern)
        .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
        .max_time(Duration::from_millis(query.max_time_ms))
        .projection(doc! {(query.projection.0): query.projection.1})
        .session(session)
        .await
        .map_err(binding_driver_error)?
        .is_some())
}
