//! Persisted revision-bound certificates over the active Agent log BSON.

use cma_kit_mongo::majority_collection;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry, AgentLogKind};
use mongodb::{
    bson::{self, spec::BinarySubtype, Binary, Document, RawDocumentBuf},
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    active_proof_filter, publication_plan::PublicationPlan, segment_source_rows, write_active_proof,
};
use crate::{
    agent_log_reader_rules::{
        active_proof_state, active_proof_wire_fields_match, active_proof_write_confirmed,
        active_tail_complete, charge_segment_row, creation_lineage, segmented_append_sequence,
        source_row, ActiveProofState, SourceRow,
    },
    agent_log_segments::{corrupt, digest, Head, MAX_BYTES},
};

#[derive(Debug)]
pub enum ActiveProofStorageError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}

impl From<SandboxStoreError> for ActiveProofStorageError {
    // formal: no decision — Preserve the domain error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActiveProof {
    #[serde(rename = "_id")]
    id: String,
    format_version: i64,
    head: Head,
    agent_revision: i64,
    leaves: Binary,
    proof_sha256: Binary,
}

impl ActiveProof {
    // formal: no decision — Borrow or copy the stored head.
    pub fn head(&self) -> &Head {
        &self.head
    }

    // formal: no decision — Borrow or copy the stored Agent revision.
    pub fn agent_revision(&self) -> i64 {
        self.agent_revision
    }

    // formal: no decision — Borrow or copy the stored leaf bytes.
    pub fn leaves(&self) -> &Binary {
        &self.leaves
    }

    // formal: blocked — Assemble the existing BSON proof and checksum. | BSON and checksum representation | agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
    pub fn new(
        head: &Head,
        agent_revision: u64,
        leaves: Binary,
    ) -> Result<Self, SandboxStoreError> {
        let agent_revision = i64::try_from(agent_revision).map_err(|_| corrupt())?;
        let proof_sha256 = checksum(head, agent_revision, &leaves)?;
        let value = Self {
            id: head.agent_id.clone(),
            format_version: 1,
            head: head.clone(),
            agent_revision,
            leaves,
            proof_sha256,
        };
        value.validate()?;
        Ok(value)
    }

    // formal: blocked — Read the BSON fields for the verified wire rule, then verify the retained checksum. | BSON and checksum representation | agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        self.head.validate()?;
        if !active_proof_wire_fields_match(
            self.id == self.head.agent_id,
            self.format_version,
            self.agent_revision,
            self.leaves.subtype == BinarySubtype::Generic,
            i64::try_from(self.leaves.bytes.len()).ok(),
            self.head.active_count,
        ) || self.proof_sha256 != checksum(&self.head, self.agent_revision, &self.leaves)?
        {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: blocked — Preserve the original event BSON and checksum inputs. | BSON and checksum representation | active_proof_rollover_keeps_only_the_new_source_bytes
    pub fn successor(
        before: &Head,
        current_revision: u64,
        next_revision: u64,
        after: &PublicationPlan,
        prior: &Binary,
        batch: &[RawDocumentBuf],
    ) -> Result<Self, SandboxStoreError> {
        // The complete predecessor leaves came from a validated full source
        // scan or a certificate bound to that precise transaction head.
        Self::new(before, current_revision, prior.clone())?;
        let mut leaves = if after.seal.is_some() {
            Vec::new()
        } else {
            prior.bytes.clone()
        };
        for (offset, raw) in batch.iter().enumerate() {
            let seq = before
                .last_seq
                .checked_add(offset as i64 + 1)
                .ok_or_else(corrupt)?;
            leaves.extend_from_slice(
                &digest::leaf(&before.agent_id, &before.incarnation, seq, raw.as_bytes()).bytes,
            );
        }
        Self::new(&after.head, next_revision, digest::binary(leaves))
    }

    // formal: blocked — Serialize the verified proof under the original MongoDB fence. | BSON | agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
    pub fn write_spec(&self) -> Result<(Document, Document), SandboxStoreError> {
        self.validate()?;
        let filter = active_proof_filter(
            &self.id,
            &self.head.incarnation,
            self.head.revision,
            self.agent_revision,
        );
        let replacement = bson::serialize_to_document(self).map_err(|_| corrupt())?;
        Ok((filter, replacement))
    }

    // formal: blocked — Keep the caller session and original guarded replacement. | MongoDB driver | active_proof_first_creation_and_erasure_share_an_identity
    pub async fn persist_database(
        &self,
        database: &Database,
        session: &mut ClientSession,
    ) -> Result<(), ActiveProofStorageError> {
        let filter = active_proof_filter(
            &self.id,
            &self.head.incarnation,
            self.head.revision,
            self.agent_revision,
        );
        let result = write_active_proof(
            database,
            filter,
            bson::serialize_to_document(self)
                .map_err(|_| ActiveProofStorageError::Domain(corrupt()))?,
            session,
        )
        .await
        .map_err(ActiveProofStorageError::Driver)?;
        if !active_proof_write_confirmed(result.matched_count, result.upserted_id.is_some()) {
            return Err(ActiveProofStorageError::Domain(corrupt()));
        }
        Ok(())
    }
}

// formal: blocked — Compute the existing checksum from the retained BSON bytes. | BSON and SHA-256 | agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
fn checksum(
    head: &Head,
    agent_revision: i64,
    leaves: &Binary,
) -> Result<Binary, SandboxStoreError> {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent-log.active-proof.v1\0");
    digest::field(
        &mut hash,
        &bson::serialize_to_vec(head).map_err(|_| corrupt())?,
    );
    hash.update(agent_revision.to_be_bytes());
    digest::field(&mut hash, &leaves.bytes);
    Ok(digest::binary(hash.finalize().to_vec()))
}

/// Read only a certificate bound to the caller's current head.
// formal: blocked — Decode and validate the retained BSON before applying the verified freshness decision. | BSON | agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
pub fn decode_optional(
    row: Option<Document>,
    head: &Head,
    agent_revision: u64,
) -> Result<Option<Binary>, SandboxStoreError> {
    let agent_revision = i64::try_from(agent_revision).map_err(|_| corrupt())?;
    let Some(row) = row else {
        return Ok(None);
    };
    let proof: ActiveProof = bson::deserialize_from_document(row.clone()).map_err(|_| corrupt())?;
    if bson::serialize_to_document(&proof).map_err(|_| corrupt())? != row {
        return Err(corrupt());
    }
    proof.validate()?;
    match active_proof_state(
        (proof.head.revision, proof.agent_revision),
        (head.revision, agent_revision),
        proof.id == head.agent_id && proof.head.incarnation == head.incarnation,
        proof.head == *head,
    ) {
        ActiveProofState::Corrupt => Err(corrupt()),
        ActiveProofState::Stale => Ok(None),
        ActiveProofState::Current => Ok(Some(proof.leaves)),
    }
}

/// Scan the complete certified active range in the caller's existing transaction.
// formal: blocked — Read and decode raw BSON in the supplied session, then apply the verified row, byte and tail checks. | MongoDB driver and BSON | active_proof_first_creation_and_erasure_share_an_identity
pub async fn scan_active_source(
    database: &Database,
    agent: &Agent,
    head: &Head,
    session: &mut ClientSession,
    decode: impl Fn(&Document) -> Result<AgentLogEntry, SandboxStoreError>,
) -> Result<Binary, ActiveProofStorageError> {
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
    .map_err(ActiveProofStorageError::Driver)?;
    let mut next = head.active_start_seq;
    let mut bytes = 0_i64;
    let mut leaves = Vec::new();
    while let Some(raw) = cursor
        .next(&mut *session)
        .await
        .transpose()
        .map_err(ActiveProofStorageError::Driver)?
    {
        let length = i64::try_from(raw.as_bytes().len()).map_err(|_| corrupt())?;
        bytes = charge_segment_row(bytes, length, MAX_BYTES).ok_or_else(corrupt)?;
        let entry = decode(&Document::try_from(&raw).map_err(|_| corrupt())?)?;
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
        next = segmented_append_sequence(next, 0, i64::MAX).ok_or_else(corrupt)?;
    }
    if !active_tail_complete(next, head.last_seq, bytes, head.active_bytes) {
        return Err(corrupt().into());
    }
    Ok(digest::binary(leaves))
}
