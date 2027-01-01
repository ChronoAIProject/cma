//! Bounded witness for the exact published result, without retaining user input.
//! This witness is untrusted until its digest matches the immutable Publication.
use cma_core_store::agent_capacity_recovery::result_rules::{
    recovery_identity_matches, recovery_publication_accepted, recovery_result_accepted,
    recovery_result_log_matches, RecoveryIdentity, RecoveryLog, RecoveryLogBatch,
    RecoveryPublication, RecoveryResultFacts, ResultPhase, RetainedDigest,
};
use cma_core_store::agent_log_storage::{
    publication_admission::fingerprint, rollout_slots::rules::slot_fingerprint_matches,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::{RecoveryPhase, RecoveryWork},
    store::SandboxStoreError,
    Agent, AgentLogEntry, AgentLogKind,
};
use mongodb::bson::{spec::BinarySubtype, Binary};
use serde::{Deserialize, Serialize};

use crate::store::agent_log_segments::publication::{self, Publication};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::store) struct ResultBinding {
    pub agent_digest: Binary,
    pub logs_digest: Binary,
    pub agent_revision: u64,
    pub through_seq: u64,
    pub published_at: String,
}

// formal: blocked — Tell the rule whether a stored digest has the generic binary type and borrow its bytes. | BSON | Core Store proves recovery_result_accepted, which decides on both values. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_receipt_rejects_carrier_and_publication_tampering
fn retained_digest(digest: &Binary) -> RetainedDigest<'_> {
    RetainedDigest {
        generic: digest.subtype == BinarySubtype::Generic,
        bytes: &digest.bytes,
    }
}

impl ResultBinding {
    // formal: blocked — Bind the observed Agent to the original carrier request before encoding. | cross-crate call | Core Store proves recovery_identity_matches. This function passes it the Agent and the request and returns Conflict on a mismatch. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_receipt_rejects_foreign_incarnation_and_changed_current_result
    pub(super) fn new(
        agent: &Agent,
        work: &RecoveryWork,
        logs: &[AgentLogEntry],
        published_at: &str,
    ) -> Result<Self, SandboxStoreError> {
        let request = &work.request;
        if !recovery_identity_matches(
            RecoveryIdentity {
                agent: agent.id.as_str(),
                key: &agent.creation_key,
                fingerprint: &agent.creation_fingerprint,
            },
            RecoveryIdentity {
                agent: request.agent_id.as_str(),
                key: &request.creation_key,
                fingerprint: &request.creation_fingerprint,
            },
        ) {
            return Err(super::invalid());
        }
        let value = Self {
            agent_digest: publication::result_digest(agent)?,
            logs_digest: publication::result_digest(&logs)?,
            agent_revision: agent.revision,
            through_seq: agent.conversation.last_seq,
            published_at: published_at.into(),
        };
        value.validate(work)?;
        value.require_logs(work, logs)?;
        Ok(value)
    }

    // formal: blocked — Check observed work and digest shape before stored result bounds and completion time. | cross-crate call | Core Store proves recovery_result_accepted. This function passes it both digests and parses the publication time when it is asked. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_receipt_rejects_carrier_and_publication_tampering
    pub(super) fn validate(&self, work: &RecoveryWork) -> Result<(), SandboxStoreError> {
        work.validate().map_err(|_| super::invalid())?;
        if !recovery_result_accepted(
            retained_digest(&self.agent_digest),
            retained_digest(&self.logs_digest),
            self.facts(),
            work.request.failure_seq,
            || layer2_core::seconds_from_rfc3339(&self.published_at),
            result_phase(work.phase),
            work.completed_at.as_deref(),
        ) {
            return Err(super::invalid());
        }
        Ok(())
    }

    // formal: blocked — Apply retained result validation before calling the canonical digest codec. | canonical digest codec | The retained result is validated first. The codec then encodes the version label, this result and the work. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_receipt_rejects_carrier_and_publication_tampering
    pub(in crate::store) fn digest(
        &self,
        work: &RecoveryWork,
    ) -> Result<Binary, SandboxStoreError> {
        self.validate(work)?;
        publication::result_digest(&("cma.capacity-recovery.result/v2", self, work))
    }

    // formal: blocked — Apply the exact immutable publication coordinates after receipt and digest validation. | cross-crate call | Core Store proves recovery_publication_accepted. This function validates the receipt and encodes the expected digest before the call. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_receipt_rejects_carrier_and_publication_tampering
    pub(in crate::store) fn require_publication(
        &self,
        work: &RecoveryWork,
        receipt: &Publication,
    ) -> Result<(), SandboxStoreError> {
        receipt.validate()?;
        if !recovery_publication_accepted(
            &receipt.result_digest,
            &self.digest(work)?,
            |stored, computed| stored == computed,
            self.facts(),
            publication_values(receipt),
            result_phase(work.phase),
        ) {
            return Err(super::invalid());
        }
        Ok(())
    }

    // formal: blocked — Apply the exact completion log rule before validating the original digest. | cross-crate call | Core Store proves recovery_result_log_matches and slot_fingerprint_matches. This function maps an empty batch, one status row or any other batch to its input. | store::agent_capacity_recovery::receipts::tests::capacity_recovery_completion_requires_exact_retained_status_event
    pub(in crate::store) fn require_logs(
        &self,
        work: &RecoveryWork,
        logs: &[AgentLogEntry],
    ) -> Result<(), SandboxStoreError> {
        let observed = match logs {
            [] => RecoveryLogBatch::Empty,
            [entry] => match &entry.kind {
                AgentLogKind::StatusChanged { from, to } => {
                    RecoveryLogBatch::OneStatus(RecoveryLog {
                        agent: entry.agent_id.as_str(),
                        sequence: entry.seq,
                        appended_at: &entry.appended_at,
                        from: from.as_str(),
                        to: to.as_str(),
                    })
                }
                _ => RecoveryLogBatch::Other,
            },
            _ => RecoveryLogBatch::Other,
        };
        let valid = recovery_result_log_matches(
            self.facts(),
            result_phase(work.phase),
            work.request.agent_id.as_str(),
            work.target.active_turn,
            observed,
        );
        if !valid {
            return Err(super::invalid());
        }
        let computed = publication::result_digest(&logs)?;
        if !slot_fingerprint_matches(&fingerprint(&self.logs_digest), &fingerprint(&computed)) {
            return Err(super::invalid());
        }
        Ok(())
    }

    // formal: no decision — Project the original revision, through coordinate and time.
    fn facts(&self) -> RecoveryResultFacts<'_> {
        RecoveryResultFacts {
            revision: self.agent_revision,
            through: self.through_seq,
            published_at: &self.published_at,
        }
    }
}

// formal: no decision — Project the immutable receipt without interpreting its values.
pub(in crate::store::agent_capacity_recovery) fn publication_values(
    receipt: &Publication,
) -> RecoveryPublication<'_> {
    RecoveryPublication {
        expected_revision: receipt.expected_revision,
        result_revision: receipt.result_revision,
        expected_seq: receipt.expected_seq,
        last_seq: receipt.last_seq,
        appended_at: &receipt.appended_at,
    }
}

// formal: no decision — Project the four domain phases to their exact rule tags.
pub(in crate::store::agent_capacity_recovery) fn result_phase(phase: RecoveryPhase) -> ResultPhase {
    match phase {
        RecoveryPhase::Admitted => ResultPhase::Admitted,
        RecoveryPhase::Attaching => ResultPhase::Attaching,
        RecoveryPhase::Completed => ResultPhase::Completed,
        RecoveryPhase::Superseded => ResultPhase::Superseded,
    }
}
