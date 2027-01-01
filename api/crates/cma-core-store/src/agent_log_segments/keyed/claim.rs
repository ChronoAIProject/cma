//! A majority-durable attempt fence survives process loss before commit settles.
//! Receipt absence never releases it. Only a locally known abort may do so;
//! successful publication consumes it atomically with the immutable receipt.
use super::{
    driver,
    rules::{attempt_clear, next_fence, StoredFence, ATTEMPT_FENCE, ATTEMPT_FIELD},
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::{
    agent_log_reader_rules::gate_write_matched,
    agent_log_segments::{
        capture::CaptureScope,
        publication::{self, PublicationIdentity},
        TransactionLogError,
    },
};
use cma_kit_mongo::signed;
use layer2_core::{
    sandbox::{
        store::{SandboxStoreError, WorkAuthority},
        Agent, AgentLogEntry,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document},
    options::{ReadConcern, WriteConcern},
};

// formal: core — Refuse a new attempt while an earlier one is stored for this Agent. | MongoDB driver | Read the attempt field with majority read concern. | agent_log_segments::keyed::rules::attempt_clear
pub async fn ensure_clear<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
) -> Result<(), SandboxStoreError> {
    let pending = store
        .agents
        .find_one(doc! {"_id":id.as_str(),ATTEMPT_FIELD:{"$exists":true}})
        .projection(doc! {"_id":1})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(driver)?;
    if !attempt_clear(pending.as_ref()) {
        return Err(SandboxStoreError::Unavailable(
            "keyed Agent log attempt remains unresolved; reconcile its original receipt before retry".into(),
        ));
    }
    Ok(())
}

#[doc(hidden)]
// formal: blocked — Name the stored fence by its BSON type. | BSON value type | Decided by next_fence from this view. | agent_log_keyed_append::a_stored_fence_is_absent_signed_or_other
pub fn stored_fence(stored: Option<&Bson>) -> StoredFence {
    match stored {
        None => StoredFence::Absent,
        Some(Bson::Int64(value)) => StoredFence::Int64(*value),
        Some(_) => StoredFence::Other,
    }
}

pub struct Claim {
    agent_id: AgentId,
    record: Document,
}

impl Claim {
    // formal: core — Store one attempt under the next fence of the exact source Agent. | BSON and MongoDB driver | Read the majority fence and write the attempt only where source, fence and absence still match. | agent_log_segments::keyed::rules::next_fence
    pub async fn acquire<A: Sync, P: ReadPort>(
        store: AgentLogs<'_, A, P>,
        current: &Agent,
        operation: &PublicationIdentity,
        entry: &AgentLogEntry,
    ) -> Result<Self, SandboxStoreError> {
        let source = store
            .agents
            .find_one(doc! {"_id":current.id.as_str()})
            .projection(doc! {ATTEMPT_FENCE:1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(driver)?
            .ok_or(SandboxStoreError::NotFound)?;
        let previous = source.get(ATTEMPT_FENCE);
        let fence = next_fence(stored_fence(previous))
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid keyed publication fence".into()))?;
        let writer_generation = current
            .conversation
            .runtime_generation
            .map(|generation| signed(generation, "publication writer generation"))
            .transpose()
            .map_err(SandboxStoreError::Corrupt)?;
        let claim = Self {
            agent_id: current.id.clone(),
            record: doc! {
                "format_version":1_i64,
                "creation_key":&current.creation_key,"created_at":&current.created_at,
                "publication_key":&operation.key,"fingerprint":&operation.fingerprint,
                "appended_at":&operation.appended_at,
                "expected_revision":signed(current.revision,"publication revision").map_err(SandboxStoreError::Corrupt)?,
                "expected_seq":signed(current.conversation.last_seq,"publication sequence").map_err(SandboxStoreError::Corrupt)?,
                "result_digest":publication::result_digest(entry)?,
                "writer_generation":writer_generation,
                "claim_fence":fence,
            },
        };
        let source = doc! {
            "_id":current.id.as_str(),"revision":current.revision as i64,
            "last_seq":current.conversation.last_seq as i64,
            "creation_key":&current.creation_key,"creation_fingerprint":&current.creation_fingerprint,
            "record.created_at":&current.created_at,
            "record.conversation.runtime_generation":writer_generation,
            ATTEMPT_FIELD:{"$exists":false},
            ATTEMPT_FENCE:previous.cloned().unwrap_or_else(|| doc! {"$exists":false}.into()),
        };
        let attempt = doc! {"$set":{ATTEMPT_FIELD:&claim.record,ATTEMPT_FENCE:fence}};
        let result = store
            .agents
            .update_one(source, attempt)
            .write_concern(WriteConcern::majority())
            .await
            .map_err(driver)?;
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Unavailable(
                "keyed Agent log attempt is pending or its source changed; receipt absence is not KnownAbort".into(),
            ));
        }
        Ok(claim)
    }

    // formal: no decision — Name exactly the stored attempt of this claim and remove it.
    fn removal(&self) -> (Document, Document) {
        (
            doc! {"_id":self.agent_id.as_str(),ATTEMPT_FIELD:&self.record},
            doc! {"$unset":{ATTEMPT_FIELD:""}},
        )
    }

    /// This write shares the publication transaction. Abort restores the claim;
    /// a lost commit reply leaves either the claim or the completion receipt.
    // formal: core — Remove exactly this attempt with the publication. | MongoDB driver | Check the current work authority, write on the caller's transaction and require one matched row. | agent_log_reader_rules::gate_write_matched
    pub async fn consume<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        scope: &mut impl CaptureScope,
    ) -> Result<(), TransactionLogError> {
        // Expired work authority refuses this write as it refuses every write of the transaction.
        WorkAuthority::current()
            .map_err(|error| TransactionLogError::Driver(mongodb::error::Error::custom(error)))?;
        let (filter, update) = self.removal();
        let result = store
            .agents
            .update_one(filter, update)
            .session(scope.session())
            .await
            .map_err(TransactionLogError::Driver)?;
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict.into());
        }
        Ok(())
    }

    /// Called only before any commit was sent or after a positive KnownAbort.
    // formal: core — Remove exactly this attempt after a known abort. | MongoDB driver | Write with majority acknowledgement and require one matched row. | agent_log_reader_rules::gate_write_matched
    pub async fn release_known_abort<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
    ) -> Result<(), SandboxStoreError> {
        let (filter, update) = self.removal();
        let result = store
            .agents
            .update_one(filter, update)
            .write_concern(WriteConcern::majority())
            .await
            .map_err(driver)?;
        if !gate_write_matched(result.matched_count) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}
