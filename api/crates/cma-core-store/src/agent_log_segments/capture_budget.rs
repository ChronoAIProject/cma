//! Size bounded source evidence before transaction capture.
use super::{corrupt, Head, TransactionLogError};
use crate::agent_log_codec::log_id;
use futures_util::TryStreamExt;
use layer2_core::{ids::AgentId, sandbox::store::SandboxStoreError};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

/// Size the exact segment the writer will hash without retrieving its source rows.
// formal: open — Preserve exact certificate and source-size precedence and refusal.
pub async fn stale_turn_segment_bytes(
    source: &Collection<Document>,
    active_proof: Option<(&Collection<Document>, &Document)>,
    id: &AgentId,
    head: &Head,
    remaining: i64,
    session: &mut ClientSession,
) -> Result<i64, TransactionLogError> {
    if head.active_count == 0 {
        // The writer would reopen a sealed tail to locate its latest entry.
        return Err(SandboxStoreError::Conflict.into());
    }
    if let Some((proofs, row)) = active_proof {
        let revision = row.get_i64("revision").map_err(|_| corrupt())?;
        if let Some(sized) = proofs
            .find_one(doc! {
                "_id": &head.agent_id,
                "head.incarnation": &head.incarnation,
                "head.revision": head.revision,
                "agent_revision": revision,
            })
            .projection(doc! {"_id": 0, "proof_bytes": {"$bsonSize": "$$ROOT"}})
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?
        {
            let proof_bytes = i64::from(sized.get_i32("proof_bytes").map_err(|_| corrupt())?);
            if proof_bytes > remaining {
                return Ok(proof_bytes);
            }
            let latest = source
                .find_one(doc! {"_id":log_id(id, head.last_seq as u64)})
                .projection(doc! {"_id": 0, "proof_bytes": {"$bsonSize": "$$ROOT"}})
                .session(&mut *session)
                .await
                .map_err(TransactionLogError::Driver)?
                .ok_or_else(corrupt)?;
            return Ok(i64::from(
                latest.get_i32("proof_bytes").map_err(|_| corrupt())?,
            ));
        }
    }
    if head.active_bytes > remaining {
        return Ok(head.active_bytes);
    }
    let mut cursor = source
        .aggregate([
            doc! {"$match": {"agent_id": id.as_str(), "seq": {
                "$gte": head.active_start_seq, "$lte": head.last_seq,
            }}},
            doc! {"$group": {"_id": null, "bytes": {"$sum": {"$toLong": {"$bsonSize": "$$ROOT"}}}}},
        ])
        .max_time(std::time::Duration::from_secs(1))
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let totals = cursor
        .stream(session)
        .try_next()
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(corrupt)?;
    let bytes = totals.get_i64("bytes").map_err(|_| corrupt())?;
    if bytes != head.active_bytes {
        return Err(corrupt().into());
    }
    Ok(bytes)
}
