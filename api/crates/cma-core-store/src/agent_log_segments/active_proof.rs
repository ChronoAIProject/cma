//! A separately versioned, revision-bound proof of the original active BSON.
//! Older writers invalidate it automatically by advancing the log head.
use super::{corrupt, digest, Head, TransactionLogError};
use crate::{
    agent_log_reader_rules::{active_proof_state, active_proof_write_confirmed, ActiveProofState},
    agent_log_storage::{active_proof_filter, write_active_proof, ACTIVE_PROOFS},
    stale_turns::proof_budget::find_with_proof_budget,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{self, doc, Binary, Document, RawDocumentBuf},
    ClientSession, Database,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
    // formal: no decision — Direct projection of the stored head.
    pub fn head(&self) -> &Head {
        &self.head
    }

    // formal: no decision — Direct projection of the stored signed revision.
    pub fn agent_revision(&self) -> i64 {
        self.agent_revision
    }

    // formal: no decision — Direct projection of the stored leaves.
    pub fn leaves(&self) -> &Binary {
        &self.leaves
    }

    // formal: open — Validate the signed revision and constructed certificate.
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

    // formal: open — Check the exact head, leaves, revision and checksum.
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        self.head.validate()?;
        if self.id != self.head.agent_id
            || self.format_version != 1
            || self.leaves.subtype != mongodb::bson::spec::BinarySubtype::Generic
            || i64::try_from(self.leaves.bytes.len()).ok() != self.head.active_count.checked_mul(32)
            || self.agent_revision < 1
            || self.proof_sha256 != checksum(&self.head, self.agent_revision, &self.leaves)?
        {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: open — Preserve the prior leaves unless the append rolls to a successor segment.
    pub fn successor(
        before: &Head,
        current_revision: u64,
        next_revision: u64,
        after: &super::writer_plan::PublicationPlan,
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

    // formal: open — Bind the validated row and its precise incarnation/revision fence.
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

    // formal: open — Connect write_spec's validated BSON to the exact session-bound upsert and acknowledgement.
    pub async fn persist(
        &self,
        database: &Database,
        session: &mut ClientSession,
    ) -> Result<(), TransactionLogError> {
        let (filter, replacement) = self.write_spec()?;
        let result = write_active_proof(database, filter, replacement, session)
            .await
            .map_err(TransactionLogError::Driver)?;
        if !active_proof_write_confirmed(result.matched_count, result.upserted_id.is_some()) {
            return Err(corrupt().into());
        }
        Ok(())
    }
}

// formal: open — Bind the encoded head, signed Agent revision and leaves to the checksum input.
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

/// Read the Agent's certificate with the caller's snapshot and writer budget.
// formal: open — Preserve the exact point filter, caller snapshot and writer proof budget.
pub async fn read_row(
    database: &Database,
    agent_id: &str,
    session: &mut ClientSession,
    snapshot: bool,
) -> mongodb::error::Result<Option<Document>> {
    let rows = cma_kit_mongo::majority_collection::<Document>(database, ACTIVE_PROOFS);
    find_with_proof_budget(&rows, doc! {"_id": agent_id}, session, snapshot).await
}

// formal: open — Bind canonical BSON and exact certificate identity to the existing active_proof_state rule.
pub fn decode_optional(
    row: Option<Document>,
    head: &Head,
    agent_revision: u64,
) -> Result<Option<Binary>, TransactionLogError> {
    let agent_revision = i64::try_from(agent_revision).map_err(|_| corrupt())?;
    let Some(row) = row else {
        return Ok(None);
    };
    let proof: ActiveProof = bson::deserialize_from_document(row.clone()).map_err(|_| corrupt())?;
    if bson::serialize_to_document(&proof).map_err(|_| corrupt())? != row {
        return Err(corrupt().into());
    }
    proof.validate()?;
    match active_proof_state(
        (proof.head.revision, proof.agent_revision),
        (head.revision, agent_revision),
        proof.id == head.agent_id && proof.head.incarnation == head.incarnation,
        proof.head == *head,
    ) {
        ActiveProofState::Corrupt => Err(corrupt().into()),
        ActiveProofState::Stale => Ok(None),
        ActiveProofState::Current => Ok(Some(proof.leaves)),
    }
}

pub mod prepare;
