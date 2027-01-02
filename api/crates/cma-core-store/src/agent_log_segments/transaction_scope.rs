//! Exclusive transaction lifetime for captured publication proofs.
//!
//! The driver exposes a session id but no transaction number. Never infer
//! transaction identity from the session id or its operation/cluster time.
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, ClientSession, Collection};
use uuid::Uuid;

use crate::{
    session_point::find_in_session,
    transaction_page as page,
    transaction_terminal::publication::{
        start_read_first_transaction, start_transaction, start_transaction_with_activity,
        start_transaction_with_phase, TransactionStartError, WorkFenceAbort,
    },
    work_publication,
    work_schema::envelope,
};

pub mod rules;
use super::capture::CaptureScope;
use rules::{same_transaction, TransactionStamp};

/// One transaction that this scope has started itself. Its fields are private,
/// and only the `start` forms below build it, always after a successful start.
pub struct TransactionScope<'session> {
    session: &'session mut ClientSession,
    identity: TransactionIdentity,
}

/// Only capture code may retain this stamp. It cannot be constructed outside
/// this module, serialized, or substituted with a session id.
#[derive(Clone)]
pub struct TransactionIdentity {
    session_id: Document,
    nonce: Uuid,
}

impl<'session> TransactionScope<'session> {
    // formal: no decision — Stamp the transaction that the calling constructor has just started.
    fn opened(session: &'session mut ClientSession) -> Self {
        Self {
            identity: TransactionIdentity::new(session.id().clone()),
            session,
        }
    }

    /// A confirmed fence abort stays visible, so the control can be repeated.
    // formal: no decision — Start with a confirmed fence abort and stamp the started transaction.
    pub async fn start_agent_control(
        session: &'session mut ClientSession,
    ) -> Result<Self, TransactionStartError> {
        start_transaction_with_phase(session, WorkFenceAbort::ConfirmWriteConflict)
            .await
            .map(move |()| Self::opened(session))
    }

    /// Start the same guarded snapshot and retain its initial command activity.
    // formal: no decision — Return the scope and the activity selected by transaction_terminal::publication::start_transaction_with_activity.
    pub async fn start_agent_control_with_activity(
        session: &'session mut ClientSession,
    ) -> Result<(Self, bool, bool), TransactionStartError> {
        start_transaction_with_activity(session, WorkFenceAbort::ConfirmWriteConflict)
            .await
            .map(move |(barrier_sent, fence_ran)| (Self::opened(session), barrier_sent, fence_ran))
    }

    /// Own Create Phase C's fresh transaction. A confirmed fence abort stays
    /// visible so the caller can retry under the same custody.
    // formal: no decision — Start with a confirmed fence abort and stamp the started transaction.
    pub async fn start_create_publication(
        session: &'session mut ClientSession,
    ) -> Result<Self, TransactionStartError> {
        start_transaction_with_phase(session, WorkFenceAbort::ConfirmWriteConflict)
            .await
            .map(move |()| Self::opened(session))
    }

    /// Own a fresh snapshot/majority transaction, borrowing the caller session
    /// exclusively until release. There is deliberately no adopt constructor.
    // formal: no decision — Start the fenced transaction and stamp it.
    pub async fn start(
        session: &'session mut ClientSession,
    ) -> Result<Self, mongodb::error::Error> {
        start_transaction(session)
            .await
            .map(move |()| Self::opened(session))
    }

    /// Start a snapshot/majority transaction whose first command is a read
    /// (`Parent::load_for_seal`). When a worker publication scope is active,
    /// fall back to the full barrier and work fence before any write runs.
    // formal: no decision — Start the read-first transaction and stamp it. publication_rules::first_read decides on the barrier there.
    pub async fn start_retirement(
        session: &'session mut ClientSession,
    ) -> Result<Self, mongodb::error::Error> {
        start_read_first_transaction(session)
            .await
            .map(move |()| Self::opened(session))
    }

    /// Start settlement against a freshly observed offline parent.
    // formal: no decision — Start the unfenced settlement transaction and stamp it.
    pub async fn start_workspace_offline_removal(
        session: &'session mut ClientSession,
    ) -> Result<Self, mongodb::error::Error> {
        start_paused_settlement(session)
            .await
            .map(move |()| Self::opened(session))
    }

    /// Release consumes the scope. The caller may commit/abort and do normal
    /// outcome reconciliation; a later transaction requires a new scope/stamp.
    // formal: no decision — Give the session back and end the scope.
    pub fn release(self) -> &'session mut ClientSession {
        self.session
    }
}

/// The worker's prior parent binding is the live runtime that just stopped, so
/// no fence can hold it. The removal guards the original child custody and the
/// freshly read Paused parent in this snapshot.
// formal: blocked — Open the snapshot, then read its barrier. | MongoDB driver | The driver starts the transaction and answers the read. cma_kit_mongo::session::rules::barrier_database decides whether the read is sent. | agent_log_transaction_scope::no_scope_exists_without_a_started_transaction
async fn start_paused_settlement(session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
    cma_kit_mongo::session::start_snapshot_transaction(session).await?;
    cma_kit_mongo::session::open(session).await
}

impl TransactionScope<'_> {
    /// Caller-owned reads may join the transaction without obtaining the raw
    /// session or being able to commit, abort or restart it under an old proof.
    // formal: core — Read one row with the envelope versions of its collection. | MongoDB driver and BSON Document | The row comes back whole. | work_schema::envelope::rules::collection_has_envelope
    pub async fn find_one(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
    ) -> Result<Option<Document>, mongodb::error::Error> {
        let filter = envelope::for_collection(collection, filter);
        find_in_session(collection, filter, &mut *self.session, false).await
    }

    // formal: core — Read the projected fields of one row, with the envelope versions of its collection. | MongoDB driver and BSON Document | The caller names the fields. | work_schema::envelope::rules::collection_has_envelope
    pub async fn find_projected(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        projection: Document,
    ) -> Result<Option<Document>, mongodb::error::Error> {
        let filter = envelope::for_collection(collection, filter);
        collection
            .find_one(filter)
            .projection(projection)
            .session(&mut *self.session)
            .await
    }

    /// Bounded enumeration in this transaction. No cursor, callback or raw
    /// session escapes; callers cannot change transaction identity mid-read.
    // formal: no decision — Read the page with every field.
    pub async fn find_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
    ) -> Result<Vec<Document>, mongodb::error::Error> {
        self.find_projected_page(collection, filter, sort, limit, None)
            .await
    }

    // formal: core — Refuse an unsupported page size before the read and keep the page inside its row and byte budget. | MongoDB cursor and BSON Document | The projection of the caller is passed on. Also decided by rules::page_addition, work_schema::envelope::rules::collection_has_envelope. | rules::transaction_page_limit
    pub async fn find_projected_page(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        sort: Document,
        limit: u32,
        projection: Option<Document>,
    ) -> Result<Vec<Document>, mongodb::error::Error> {
        page::validate_limit(limit)?;
        let query = collection
            .find(envelope::for_collection(collection, filter))
            .sort(sort)
            .limit(i64::from(limit))
            .batch_size(limit);
        let query = match projection {
            Some(projection) => query.projection(projection),
            None => query,
        };
        let mut cursor = query.session(&mut *self.session).await?;
        page::collect(cursor.stream(&mut *self.session), limit).await
    }

    // formal: core — Write one row under the claims of the current work. | MongoDB driver and work authority chain | An ended claim refuses before the write is sent. | work_publication::rules::collection_claim
    pub async fn update_one(
        &mut self,
        collection: &Collection<Document>,
        filter: Document,
        update: impl Into<mongodb::options::UpdateModifications>,
    ) -> Result<mongodb::results::UpdateResult, mongodb::error::Error> {
        let filter = work_publication::for_collection(collection, filter)
            .map_err(mongodb::error::Error::custom)?;
        collection
            .update_one(filter, update)
            .session(&mut *self.session)
            .await
    }

    // formal: no decision — Insert the supplied row in this transaction.
    pub async fn insert_one(
        &mut self,
        collection: &Collection<Document>,
        document: Document,
    ) -> Result<mongodb::results::InsertOneResult, mongodb::error::Error> {
        collection
            .insert_one(document)
            .session(&mut *self.session)
            .await
    }

    /// Lend the session to one operation of the current transaction. Never
    /// commit, abort or restart it here: a proof of this scope would survive.
    /// Release consumes the scope before commit or abort.
    // formal: no decision — Lend the session of the started transaction.
    pub fn session(&mut self) -> &mut ClientSession {
        self.session
    }

    // formal: no decision — Copy the stamp of this scope.
    pub fn identity(&self) -> TransactionIdentity {
        self.identity.clone()
    }

    /// Accept a proof only in the transaction that captured it.
    // formal: core — Refuse a proof of another transaction, also of a later one on the same session. | BSON Document equality | Pass the refusal on. | agent_log_segments::transaction_scope::rules::same_transaction
    pub fn require(&self, identity: &TransactionIdentity) -> Result<(), SandboxStoreError> {
        self.identity.require(identity)
    }
}

impl TransactionIdentity {
    // formal: blocked — Name one transaction by its session and a fresh nonce. | MongoDB session id and UUID | The random nonce tells two transactions on one session apart. same_transaction compares them. | agent_log_segments::transaction_scope::tests::later_transaction_on_the_same_session_cannot_reuse_the_proof
    fn new(session_id: Document) -> Self {
        Self {
            session_id,
            nonce: Uuid::new_v4(),
        }
    }

    // formal: no decision — Lend the session id beside the number of the nonce.
    fn stamp(&self) -> TransactionStamp<'_, Document> {
        TransactionStamp {
            session: &self.session_id,
            nonce: self.nonce.as_u128(),
        }
    }

    // formal: core — Refuse the stamp of another transaction. | BSON Document equality | Compare the session id as a BSON document and the nonce as a number. | agent_log_segments::transaction_scope::rules::same_transaction
    fn require(&self, other: &Self) -> Result<(), SandboxStoreError> {
        if !same_transaction(self.stamp(), other.stamp(), Document::eq) {
            return Err(SandboxStoreError::Unavailable(
                "Agent log proof belongs to another transaction scope".into(),
            ));
        }
        Ok(())
    }
}

impl CaptureScope for TransactionScope<'_> {
    type Identity = TransactionIdentity;

    // formal: no decision — Return the identity of this exclusive transaction.
    fn identity(&self) -> TransactionIdentity {
        TransactionScope::identity(self)
    }

    // formal: no decision — Compare the capture with this exclusive transaction.
    fn require(&self, identity: &TransactionIdentity) -> Result<(), SandboxStoreError> {
        TransactionScope::require(self, identity)
    }

    // formal: no decision — Return the session of this exclusive transaction.
    fn session(&mut self) -> &mut ClientSession {
        TransactionScope::session(self)
    }

    // formal: no decision — Read one Agent row in this exclusive transaction.
    fn find_agent<'a>(
        &'a mut self,
        agents: &'a Collection<Document>,
        filter: Document,
    ) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>> {
        Box::pin(self.find_one(agents, filter))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn later_transaction_on_the_same_session_cannot_reuse_the_proof() {
        let session = doc! { "id": "test-session" };
        let first = TransactionIdentity::new(session.clone());
        let proof = first.clone();
        assert!(first.require(&proof).is_ok());
        let later = TransactionIdentity::new(session);
        assert!(later.require(&proof).is_err());
    }

    #[test]
    fn another_session_cannot_reuse_the_proof_even_with_the_same_nonce() {
        let first = TransactionIdentity::new(doc! { "id": "first" });
        let other = TransactionIdentity {
            session_id: doc! { "id": "other" },
            nonce: first.nonce,
        };
        assert!(other.require(&first).is_err());
    }
}
