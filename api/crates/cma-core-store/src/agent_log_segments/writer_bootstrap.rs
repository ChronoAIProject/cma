//! Opaque proof of a complete, fenced staged legacy evidence generation.
//! Only completed staging may construct a plan; capture alone cannot do so.
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogProjectionState};
use mongodb::{
    bson::{self, Binary, Document},
    ClientSession,
};

use super::{
    capture::CapturedLog, corrupt, publication::PublicationIdentity, writer_admission::Admission,
    writer_commit::PublicationStore, writer_gate::slots::Permit,
    writer_transactions::WriterTransactions, Head, TransactionLogError,
};

#[doc(hidden)]
pub mod rules;
#[doc(hidden)]
pub mod staging;
use rules::staged_source_current;
pub use staging::stage;

pub struct BootstrapPlan {
    current: Agent,
    head: Head,
    leaves: Binary,
    projection: AgentLogProjectionState,
    operation: PublicationIdentity,
    admission: Admission,
    permit: Permit,
}

/// Everything that the staged generation was built from.
#[derive(PartialEq)]
struct StagedSource<'a> {
    current: &'a Agent,
    head: &'a Head,
    leaves: &'a Binary,
    projection: &'a AgentLogProjectionState,
    key: &'a str,
    fingerprint: &'a Binary,
    appended_at: &'a str,
    admission: Document,
}

impl BootstrapPlan {
    /// Recheck the exact staged source and original operation at final publication.
    /// The permit is consumed under its live server-time fence by persist.
    // formal: core — Publish only the source and operation that were staged. | BSON and typed equality | Compare the whole staged source with the new capture before the admission is checked again. | agent_log_segments::writer_bootstrap::rules::staged_source_current
    pub(super) fn publication_parts<I>(
        &self,
        captured: &CapturedLog<I>,
        operation: &PublicationIdentity,
        admission: &Admission,
    ) -> Result<(Head, Permit), SandboxStoreError> {
        self.head.validate()?;
        let head = staged_head(
            captured.active_head(),
            self.head.evidence_generation.clone(),
        );
        let staged = StagedSource {
            current: &self.current,
            head: &self.head,
            leaves: &self.leaves,
            projection: &self.projection,
            key: &self.operation.key,
            fingerprint: &self.operation.fingerprint,
            appended_at: &self.operation.appended_at,
            admission: bson::serialize_to_document(&self.admission).map_err(|_| corrupt())?,
        };
        let source = StagedSource {
            current: captured.agent(),
            head: &head,
            leaves: captured.active_leaf_digests(),
            projection: captured.projection(),
            key: &operation.key,
            fingerprint: &operation.fingerprint,
            appended_at: &operation.appended_at,
            admission: bson::serialize_to_document(admission).map_err(|_| corrupt())?,
        };
        if !staged_source_current(captured.format(), &staged, &source, |left, right| {
            left == right
        }) {
            return Err(SandboxStoreError::Conflict);
        }
        admission.permits(&self.current, operation, admission.kind)?;
        Ok((self.head.clone(), self.permit.clone()))
    }
}

/// A new segmented generation starts at revision one independently of
/// the legacy Agent revision. Staged facts use that same head revision.
// formal: no decision — Copy the captured head into the named new generation at revision one.
fn staged_head(captured: &Head, generation: String) -> Head {
    Head {
        revision: 1,
        evidence_generation: generation,
        ..captured.clone()
    }
}
