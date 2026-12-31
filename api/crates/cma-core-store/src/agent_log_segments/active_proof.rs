//! A separately versioned, revision-bound proof of the original active BSON.
//! Older writers invalidate it automatically by advancing the log head.
use super::{corrupt, digest, Head, TransactionLogError};
use crate::{
    agent_log_reader_rules::{active_proof_state, active_proof_write_confirmed, ActiveProofState},
    agent_log_storage::{active_proof_filter, write_active_proof},
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{self, Binary, Document, RawDocumentBuf},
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

    // formal: core — Construct the certificate for the original head and leaves. | BSON and checksum | Check the signed revision before computing the checksum and validating the result. | agent_log_segments::active_proof::rules::signed_agent_revision
    pub fn new(
        head: &Head,
        agent_revision: u64,
        leaves: Binary,
    ) -> Result<Self, SandboxStoreError> {
        let agent_revision = signed_revision(agent_revision)?;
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

    // formal: core — Check the exact head, leaves, revision and checksum. | BSON and checksum | Validate the head and stored header before comparing the original digest. | agent_log_segments::active_proof::rules::certificate_header_is_valid
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        self.head.validate()?;
        if !rules::certificate_header_is_valid(
            &self.id,
            &self.head.agent_id,
            self.format_version,
            self.leaves.subtype == mongodb::bson::spec::BinarySubtype::Generic,
            self.leaves.bytes.len(),
            self.head.active_count,
            self.agent_revision,
        ) {
            return Err(corrupt());
        }
        let expected = checksum(&self.head, self.agent_revision, &self.leaves)?;
        if !rules::certificate_digest_matches(
            self.proof_sha256.subtype == mongodb::bson::spec::BinarySubtype::Generic,
            &self.proof_sha256.bytes,
            &expected.bytes,
        ) {
            return Err(corrupt());
        }
        Ok(())
    }

    // formal: core — Retain the predecessor leaves on in-place append and bind each new leaf to its original row. | BSON and checksum | Validate the prior certificate, assemble the exact successor leaves and validate the successor certificate. | agent_log_segments::active_proof::successor::successor_leaves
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
        let leaves = successor::successor_leaves(
            successor::LeafSource {
                agent: &before.agent_id,
                incarnation: &before.incarnation,
                last: before.last_seq,
            },
            &prior.bytes,
            after.seal.is_some(),
            batch,
            |agent, incarnation, sequence, row| {
                digest::leaf(agent, incarnation, sequence, row.as_bytes()).bytes
            },
        )
        .ok_or_else(corrupt)?;
        Self::new(&after.head, next_revision, digest::binary(leaves))
    }

    // formal: core — Encode the validated certificate and its exact prior-revision fence. | BSON | Validate the certificate, encode the fence from its original coordinates, and serialize that same certificate. | agent_log_storage::write_plan::prior_proof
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

    // formal: core — Persist the validated replacement and classify its acknowledgement. | MongoDB driver | Pass the same filter and replacement on the caller session and observe the original match count and upsert presence. | agent_log_reader_rules::active_proof_write_confirmed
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

// formal: core — Bind the encoded head, signed Agent revision and leaves to the checksum input. | BSON and SHA-256 | Stream the proved frame with the original counted head and leaf fields. | agent_log_segments::active_proof::frame::checksum_frame
fn checksum(
    head: &Head,
    agent_revision: i64,
    leaves: &Binary,
) -> Result<Binary, SandboxStoreError> {
    let head = bson::serialize_to_vec(head).map_err(|_| corrupt())?;
    let frame = frame::checksum_frame(&head, agent_revision, &leaves.bytes);
    let mut hash = Sha256::new();
    hash.update(frame.domain);
    digest::field(&mut hash, frame.encoded_head);
    hash.update(frame.signed_revision);
    digest::field(&mut hash, frame.leaves);
    let output = hash.finalize();
    Ok(digest::binary(output.to_vec()))
}

// formal: core — Read the Agent revision at its signed width. | Layer 2 Agent revision | Report a revision above the signed range as corrupt. | agent_log_segments::active_proof::rules::signed_agent_revision
fn signed_revision(revision: u64) -> Result<i64, SandboxStoreError> {
    rules::signed_agent_revision(revision).ok_or_else(corrupt)
}

// formal: core — Compare the certificate's scope and Head with the captured Head. | BSON | Project both Heads with every original field. | agent_log_segments::active_proof::readback::compare_heads
fn same_position(proof: &ActiveProof, head: &Head) -> (bool, bool) {
    readback::compare_heads(&proof.id, head_readback(&proof.head), head_readback(head))
}

// formal: core — Return the leaves only of the certificate that is current for this Head and Agent revision. | BSON | Require the canonical document and a valid certificate, then classify its position. | agent_log_reader_rules::active_proof_state
pub fn decode_optional(
    row: Option<Document>,
    head: &Head,
    agent_revision: u64,
) -> Result<Option<Binary>, TransactionLogError> {
    let agent_revision = signed_revision(agent_revision)?;
    let Some(row) = row else {
        return Ok(None);
    };
    let proof: ActiveProof = bson::deserialize_from_document(row.clone()).map_err(|_| corrupt())?;
    if bson::serialize_to_document(&proof).map_err(|_| corrupt())? != row {
        return Err(corrupt().into());
    }
    proof.validate()?;
    let (same_scope, same_head) = same_position(&proof, head);
    match active_proof_state(
        (proof.head.revision, proof.agent_revision),
        (head.revision, agent_revision),
        same_scope,
        same_head,
    ) {
        ActiveProofState::Corrupt => Err(corrupt().into()),
        ActiveProofState::Stale => Ok(None),
        ActiveProofState::Current => Ok(Some(proof.leaves)),
    }
}

// formal: core — Confirm all original Head fields, including predecessor type and bytes. | BSON Binary | Project both Heads and keep only the full comparison result. | agent_log_segments::active_proof::readback::compare_heads
pub(super) fn same_head(expected: &Head, observed: &Head) -> bool {
    let (_, exact) = readback::compare_heads(
        &expected.agent_id,
        head_readback(expected),
        head_readback(observed),
    );
    exact
}

// formal: blocked — Name the family, code and bytes of one stored binary value. | BSON binary subtype | Decided by readback::predecessor from this view. | active_certificate_readback::every_subtype_code_keeps_its_family_and_bytes
#[doc(hidden)]
pub fn subtype_facts(binary: &Binary) -> (bool, bool, u8, &[u8]) {
    use mongodb::bson::spec::BinarySubtype;
    (
        matches!(binary.subtype, BinarySubtype::UserDefined(_)),
        matches!(binary.subtype, BinarySubtype::Reserved(_)),
        binary.subtype.into(),
        binary.bytes.as_slice(),
    )
}

// formal: core — Give compare_heads every original Head field and the exact predecessor tag. | BSON binary subtypes | Name the predecessor with subtype_facts. | agent_log_segments::active_proof::readback::predecessor
fn head_readback(head: &Head) -> readback::HeadReadback<'_> {
    let predecessor = head.previous_seal.as_ref().map(subtype_facts);
    readback::HeadReadback {
        owner: &head.agent_id,
        incarnation: &head.incarnation,
        evidence_generation: &head.evidence_generation,
        migration_id: &head.migration_id,
        required_reader: &head.required_reader,
        coordinates: [
            head.format_version,
            head.revision,
            head.active_ordinal,
            head.active_start_seq,
            head.last_seq,
            head.active_count,
            head.active_bytes,
            head.lifetime_count,
            head.lifetime_bytes,
            head.projection_format,
            head.projection_through,
        ],
        predecessor: readback::predecessor(predecessor),
    }
}

pub mod frame;
pub mod prepare;
pub mod prepare_command;
pub mod readback;
pub mod rules;
pub mod stored;
#[doc(hidden)]
pub mod stored_rules;
pub mod successor;
