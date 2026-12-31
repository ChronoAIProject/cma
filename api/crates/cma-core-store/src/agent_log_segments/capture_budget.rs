//! Size bounded source evidence before transaction capture.
use super::{corrupt, reads::routing::rules::active_byte_count_matches, Head, TransactionLogError};
use crate::{agent_log_codec::log_id, agent_log_storage::active_tail_source_filter};
use futures_util::TryStreamExt;
use layer2_core::{ids::AgentId, sandbox::store::SandboxStoreError};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};
use std::future::Future;

pub mod rules;

use rules::{certificate_point, sizing_read, sizing_start, SizingRead, SizingStart};

pub trait SegmentSizes<Proof> {
    fn proof_bytes(
        &mut self,
        proof: Proof,
    ) -> impl Future<Output = Result<Option<i64>, TransactionLogError>> + Send;
    fn latest_bytes(
        &mut self,
        position: i64,
    ) -> impl Future<Output = Result<i64, TransactionLogError>> + Send;
    fn active_bytes(
        &mut self,
        start: i64,
        end: i64,
    ) -> impl Future<Output = Result<i64, TransactionLogError>> + Send;
}

// formal: core — Choose the smallest exact size read that the remaining budget allows. | Async read port and BSON | Size the certificate first, then read the latest row or the full tail as the plan says. | agent_log_segments::capture_budget::rules::sizing_read
pub async fn segment_bytes_with_reader<R, Proof>(
    reader: &mut R,
    proof: Option<Proof>,
    head: &Head,
    remaining: i64,
) -> Result<i64, TransactionLogError>
where
    R: SegmentSizes<Proof>,
    Proof: Send,
{
    let proof_bytes = certificate_bytes(reader, head, proof).await?;
    match sizing_read(proof_bytes, head.active_bytes, remaining) {
        SizingRead::OverBudget(bytes) => Ok(bytes),
        SizingRead::Latest => reader.latest_bytes(head.last_seq).await,
        SizingRead::Aggregate => tail_bytes(reader, head).await,
    }
}

// formal: core — Size the certificate only of a non-empty active segment. | Async read port | Report an empty segment as a conflict and a missing certificate as unsized. | agent_log_segments::capture_budget::rules::sizing_start
async fn certificate_bytes<R, Proof>(
    reader: &mut R,
    head: &Head,
    proof: Option<Proof>,
) -> Result<Option<i64>, TransactionLogError>
where
    R: SegmentSizes<Proof>,
    Proof: Send,
{
    match sizing_start(head.active_count, proof) {
        SizingStart::Conflict => Err(SandboxStoreError::Conflict.into()),
        SizingStart::ReadProof(proof) => reader.proof_bytes(proof).await,
        SizingStart::Uncertified => Ok(None),
    }
}

// formal: core — Require the exact stored byte count of the full active tail. | Async read port | Sum the captured range and report any other total as corrupt. | agent_log_segments::reads::routing::rules::active_byte_count_matches
async fn tail_bytes<R, Proof>(reader: &mut R, head: &Head) -> Result<i64, TransactionLogError>
where
    R: SegmentSizes<Proof>,
{
    let bytes = reader
        .active_bytes(head.active_start_seq, head.last_seq)
        .await?;
    if !active_byte_count_matches(bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    Ok(bytes)
}

/// Size the exact segment the writer will hash without retrieving its source rows.
// formal: core — Measure the original segment on the caller's session. | MongoDB driver | Supply the original handles and session to the size plan. | agent_log_segments::capture_budget::rules::sizing_start
pub async fn stale_turn_segment_bytes(
    source: &Collection<Document>,
    active_proof: Option<(&Collection<Document>, &Document)>,
    id: &AgentId,
    head: &Head,
    remaining: i64,
    session: &mut ClientSession,
) -> Result<i64, TransactionLogError> {
    let mut reader = MongoSegmentSizes {
        source,
        id,
        head,
        session,
    };
    segment_bytes_with_reader(&mut reader, active_proof, head, remaining).await
}

struct MongoSegmentSizes<'a> {
    source: &'a Collection<Document>,
    id: &'a AgentId,
    head: &'a Head,
    session: &'a mut ClientSession,
}

impl SegmentSizes<(&Collection<Document>, &Document)> for MongoSegmentSizes<'_> {
    // formal: core — Size only the certificate with this exact incarnation, Head revision and Agent revision. | MongoDB driver and BSON | Read its stored size on the transaction session, or nothing when there is no such certificate. | agent_log_segments::capture_budget::rules::certificate_point
    async fn proof_bytes(
        &mut self,
        (proofs, row): (&Collection<Document>, &Document),
    ) -> Result<Option<i64>, TransactionLogError> {
        let revision = row.get_i64("revision").map_err(|_| corrupt())?;
        let point = certificate_point(
            &self.head.agent_id,
            &self.head.incarnation,
            self.head.revision,
            revision,
        );
        let sized = proofs
            .find_one(doc! {
                (point.identity.0): point.identity.1,
                (point.incarnation.0): point.incarnation.1,
                (point.head_revision.0): point.head_revision.1,
                (point.agent_revision.0): point.agent_revision.1,
            })
            .projection(doc! {"_id": 0, "proof_bytes": {"$bsonSize": "$$ROOT"}})
            .session(&mut *self.session)
            .await
            .map_err(TransactionLogError::Driver)?;
        Ok(sized
            .map(|row| {
                row.get_i32("proof_bytes")
                    .map(i64::from)
                    .map_err(|_| corrupt())
            })
            .transpose()?)
    }

    // formal: core — Measure the requested source point on the transaction session. | MongoDB driver and BSON | Address the exact row and report an absent row as corrupt. | agent_log_codec::key::agent_log_key
    async fn latest_bytes(&mut self, position: i64) -> Result<i64, TransactionLogError> {
        let latest = self
            .source
            .find_one(doc! {"_id":log_id(self.id, position as u64)})
            .projection(doc! {"_id": 0, "proof_bytes": {"$bsonSize": "$$ROOT"}})
            .session(&mut *self.session)
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?;
        Ok(i64::from(
            latest.get_i32("proof_bytes").map_err(|_| corrupt())?,
        ))
    }

    // formal: core — Sum the stored size of every row in the selected closed range. | MongoDB driver and BSON | Aggregate on the transaction session within one second. | agent_log_storage::publication_read_plan::tail_filter
    async fn active_bytes(&mut self, start: i64, end: i64) -> Result<i64, TransactionLogError> {
        let mut cursor = self.source
            .aggregate([
                doc! {"$match": active_tail_source_filter(self.id.as_str(), start, end)},
                doc! {"$group": {"_id": null, "bytes": {"$sum": {"$toLong": {"$bsonSize": "$$ROOT"}}}}},
            ])
            .max_time(std::time::Duration::from_secs(1))
            .session(&mut *self.session)
            .await
            .map_err(TransactionLogError::Driver)?;
        let totals = cursor
            .stream(self.session)
            .try_next()
            .await
            .map_err(TransactionLogError::Driver)?
            .ok_or_else(corrupt)?;
        Ok(totals.get_i64("bytes").map_err(|_| corrupt())?)
    }
}
