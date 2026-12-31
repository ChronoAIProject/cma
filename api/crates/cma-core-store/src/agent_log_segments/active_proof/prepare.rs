//! Single-session preparation of an original active log certificate.
use super::{decode_optional, rules::signed_agent_revision, ActiveProof};
use crate::{
    agent_log_codec::read_entry,
    agent_log_reader_rules::{
        active_tail_complete, charge_segment_row, creation_lineage, prepared_active_proof,
        source_row, PreparedActiveProof, SourceRow,
    },
    agent_log_segments::{
        corrupt, digest, projection, read_observation::ReadPort, reads::metadata, Head,
        TransactionLogError, HEADS, MAX_BYTES, PROJECTIONS,
    },
    agent_log_storage::{
        fence_prepared_active_head, prepared_active_agent_write, segment_source_rows, ACTIVE_PROOFS,
    },
    stale_turns::proof_budget::find_with_proof_budget,
};
use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogKind};
use mongodb::{
    bson::{self, doc, Binary, Document, RawDocumentBuf},
    ClientSession, Database,
};

// formal: core — Reject out-of-range revisions before the measured certificate read. | MongoDB driver | Preserve the caller session and snapshot flag and decode the selected row. | active_proof::rules::active_certificate_revision_rule
pub async fn read_database<P: ReadPort>(
    database: &Database,
    head: &Head,
    agent_revision: u64,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<Binary>, TransactionLogError> {
    signed_agent_revision(agent_revision).ok_or_else(corrupt)?;
    let rows = majority_collection::<Document>(database, ACTIVE_PROOFS);
    let query = find_with_proof_budget(&rows, doc! {"_id": &head.agent_id}, session, snapshot);
    let row = P::measure_segmented_point(query)
        .await
        .map_err(TransactionLogError::Driver)?;
    decode_optional(row, head, agent_revision)
}

// formal: open — Compare the existing certificate after validating the entire original active tail.
pub async fn prepare_transaction<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    session: &mut ClientSession,
) -> Result<ActiveProof, TransactionLogError> {
    let (agent, head) = current::<P>(database, agent_id, session, false).await?;
    let existing = read_database::<P>(database, &head, agent.revision, session, false).await?;
    let leaves = scan(database, &agent, &head, session).await?;
    let proof = ActiveProof::new(&head, agent.revision, leaves)?;
    match prepared_active_proof(existing.as_ref().map(|leaves| leaves == proof.leaves())) {
        PreparedActiveProof::Publish => publish_prepared(database, &agent, &proof, session).await?,
        PreparedActiveProof::Retain => {}
        PreparedActiveProof::Conflict => return Err(corrupt().into()),
    }
    Ok(proof)
}

// formal: open — Preserve the exact no-op head and Agent fences before the certificate upsert.
pub async fn publish_prepared(
    database: &Database,
    agent: &Agent,
    proof: &ActiveProof,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let head = proof.head();
    let agent_id = agent.id.as_str();
    // Exact no-op replacement participates in the same head write as every
    // publication. A competing writer must conflict or make readback stale.
    let heads = majority_collection::<Document>(database, HEADS);
    let canonical_head = bson::serialize_to_document(head).map_err(|_| corrupt())?;
    if fence_prepared_active_head(&heads, canonical_head, &mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .matched_count
        != 1
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    let agents = majority_collection::<Document>(database, "agents");
    let revision = i64::try_from(agent.revision).map_err(|_| corrupt())?;
    let (filter, update) =
        prepared_active_agent_write(agent_id, revision, &head.incarnation, head.revision);
    if agents
        .update_one(filter, update)
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .matched_count
        != 1
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    proof.persist(database, session).await
}

// formal: open — Bind the Agent, head, projection and preceding seal in the same snapshot.
pub async fn current<P: ReadPort>(
    database: &Database,
    agent_id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(Agent, Head), TransactionLogError> {
    let agents = majority_collection::<Document>(database, "agents");
    let row = find_with_proof_budget(&agents, doc! {"_id":agent_id}, session, snapshot)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    let agent = P::read_agent(&row)?;
    let head =
        metadata::read_head_inner::<P>(database, None, &row, session, snapshot, None, None, None)
            .await?;
    let projections = majority_collection::<Document>(database, PROJECTIONS);
    let projection = find_with_proof_budget(&projections, doc! {"_id":agent_id}, session, snapshot)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(corrupt)?;
    projection::validate_projection::<P>(projection, &agent, &head)?;
    if head.active_ordinal > 0 {
        metadata::seal_at_from::<P>(
            database,
            &head,
            head.active_ordinal - 1,
            session,
            snapshot,
            None,
        )
        .await?
        .precedes(&head)?;
    }
    Ok((agent, head))
}

// formal: open — Decode every original source row, bind creation identity and match active tail count and bytes.
pub async fn scan(
    database: &Database,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
) -> Result<Binary, TransactionLogError> {
    let source = majority_collection::<RawDocumentBuf>(database, "agent_log");
    let mut cursor = segment_source_rows(
        &source,
        agent.id.as_str(),
        head.active_start_seq,
        head.last_seq,
        false,
    )
    .session(&mut *session)
    .await
    .map_err(TransactionLogError::Driver)?;
    let mut next = head.active_start_seq;
    let mut bytes = 0_i64;
    let mut leaves = Vec::new();
    while let Some(raw) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(TransactionLogError::Driver)?
    {
        let length = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, length, MAX_BYTES).ok_or_else(corrupt)?;
        let entry = read_entry(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
        if source_row(
            entry.agent_id == agent.id,
            i64::try_from(entry.seq).ok(),
            next,
            head.last_seq,
            matches!(&entry.kind, AgentLogKind::Created { .. }),
        ) != SourceRow::Accepted
        {
            return Err(corrupt().into());
        }
        if let AgentLogKind::Created {
            workspace_id,
            worktree_id,
        } = &entry.kind
        {
            if !creation_lineage(
                entry.seq,
                workspace_id.as_str(),
                worktree_id.as_str(),
                agent.workspace_id.as_str(),
                agent.creation_worktree_id().as_str(),
            ) {
                return Err(corrupt().into());
            }
        }
        leaves.extend_from_slice(
            &digest::leaf(agent.id.as_str(), &head.incarnation, next, raw.as_bytes()).bytes,
        );
        next += 1;
    }
    if !active_tail_complete(next, head.last_seq, bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    Ok(digest::binary(leaves))
}
