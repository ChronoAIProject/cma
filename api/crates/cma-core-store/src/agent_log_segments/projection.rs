//! Bounded semantic state and indexed source references shared by all writers.
use super::{
    corrupt,
    evidence::{read_evidence, EvidenceRecord},
    preview_budget::PreviewBudget,
    read_observation::ReadPort,
    writer_projection::Projection,
    Head, TransactionLogError,
};
use crate::stale_turns::proof_budget::find_with_proof_budget;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{
    bson::{self, Document},
    ClientSession, Collection,
};
use std::marker::PhantomData;

pub mod identity;
pub mod point;
pub mod stored;
use point::{read_point, rules::PointLookup, MongoPoint};

// formal: core — Read and validate the exact projection at the caller’s snapshot. | MongoDB driver and BSON | Read the one row of this Agent within the caller's budget and require it before validation. | agent_log_segments::projection::identity::plan_projection_read
pub async fn read_budgeted<P: ReadPort>(
    projections: &Collection<Document>,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    // An established snapshot needs its own read concern. A transaction retains its own.
    let snapshot = session.snapshot_time().is_some();
    let mut reader = MongoPoint::<P> {
        collection: projections,
        session,
        port: PhantomData,
    };
    let row = read_point(
        &mut reader,
        PointLookup::Projection {
            agent: &head.agent_id,
        },
        budget,
        snapshot,
    )
    .await?
    .ok_or_else(corrupt)?;
    validate_projection::<P>(row, agent, head)
}

// formal: core — Decode the stored projection and apply its original observation and validation. | BSON and layer2_core projection | Compare the stored identity, position and revision with the Head before validating the aggregate. | agent_log_segments::projection::identity::plan_projection_read
pub fn validate_projection<P: ReadPort>(
    row: Document,
    agent: &Agent,
    head: &Head,
) -> Result<AgentLogProjectionState, TransactionLogError> {
    let projection: Projection = bson::deserialize_from_document(row).map_err(|_| corrupt())?;
    use identity::{plan_projection_read, ProjectionHead, ProjectionRead, StoredProjection};
    let plan = plan_projection_read(
        ProjectionHead {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            evidence_generation: &head.evidence_generation,
            last: head.last_seq,
            revision: head.revision,
        },
        StoredProjection {
            head: ProjectionHead {
                agent: &projection.agent_id,
                incarnation: &projection.incarnation,
                evidence_generation: &projection.evidence_generation,
                last: projection.through_seq,
                revision: projection.head_revision,
            },
            format: projection.format_version,
            record_through: projection.record.through_seq,
        },
    );
    match plan {
        ProjectionRead::Foreign => return Err(corrupt().into()),
        ProjectionRead::Inconsistent { through, expected } => {
            P::evidence_lag("projection", through, expected);
            return Err(corrupt().into());
        }
        ProjectionRead::Current { through, expected } => {
            P::evidence_lag("projection", through, expected)
        }
    }
    projection
        .record
        .validate_aggregate(agent)
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(projection.record)
}

// formal: core — Preserve the exact evidence identity, budget and snapshot concern. | MongoDB driver and BSON | Query the exact identity of this generation and validate the returned header and record. | agent_log_segments::evidence::header::record_allowed
pub async fn evidence_budgeted<P: ReadPort>(
    evidence: &Collection<Document>,
    head: &Head,
    kind: &str,
    key: &str,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Option<EvidenceRecord>, TransactionLogError> {
    let snapshot = session.snapshot_time().is_some();
    let mut reader = MongoPoint::<P> {
        collection: evidence,
        session,
        port: PhantomData,
    };
    let row = read_point(
        &mut reader,
        PointLookup::Evidence {
            agent: &head.agent_id,
            incarnation: &head.incarnation,
            generation: &head.evidence_generation,
            kind,
            key,
        },
        budget,
        snapshot,
    )
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    read_evidence(head, kind, key, row)
        .map(Some)
        .map_err(Into::into)
}
