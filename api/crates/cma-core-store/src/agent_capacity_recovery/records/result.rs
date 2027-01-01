//! Bounded witness for the exact published result, without retaining user input.
//! This witness is untrusted until its digest matches the immutable Publication.
use crate::agent_capacity_recovery::result_rules::{
    recovery_identity_matches, recovery_publication_accepted, recovery_result_accepted,
    recovery_result_log_matches, RecoveryIdentity, RecoveryLog, RecoveryLogBatch,
    RecoveryPublication, RecoveryResultFacts, ResultPhase, RetainedDigest,
};
use crate::agent_log_storage::{
    publication_admission::fingerprint, rollout_slots::rules::slot_fingerprint_matches,
};
use layer2_core::sandbox::{
    agent_capacity_recovery::state::{RecoveryPhase, RecoveryWork},
    store::SandboxStoreError,
    Agent, AgentLogEntry, AgentLogKind,
};
use mongodb::bson::{spec::BinarySubtype, Binary};
use serde::{Deserialize, Serialize};

use crate::agent_log_segments::publication::{self, Publication};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultBinding {
    pub agent_digest: Binary,
    pub logs_digest: Binary,
    pub agent_revision: u64,
    pub through_seq: u64,
    pub published_at: String,
}

// formal: blocked — Tell the rule whether a stored digest has the generic binary type and borrow its bytes. | BSON | Core Store proves recovery_result_accepted, which decides on both values. | recovery_result::recovery_result_requires_the_exact_completion_time
fn retained_digest(digest: &Binary) -> RetainedDigest<'_> {
    RetainedDigest {
        generic: digest.subtype == BinarySubtype::Generic,
        bytes: &digest.bytes,
    }
}

impl ResultBinding {
    // formal: core — Bind the observed Agent to the original carrier request before encoding. | BSON, digest and Layer 2 types | Project both identities, then derive the two digests. | agent_capacity_recovery::result_rules::recovery_identity_matches
    pub fn new(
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

    // formal: core — Check observed work and digest shape before stored result bounds and completion time. | BSON, digest and Layer 2 types | Observe the shape of both digests and parse the publication time when it is asked. | agent_capacity_recovery::result_rules::recovery_result_accepted
    pub fn validate(&self, work: &RecoveryWork) -> Result<(), SandboxStoreError> {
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

    // formal: core — Apply retained result validation before calling the canonical digest codec. | BSON, digest and Layer 2 types | Hash the versioned result and work. | agent_capacity_recovery::result_rules::recovery_result_accepted
    pub fn digest(&self, work: &RecoveryWork) -> Result<Binary, SandboxStoreError> {
        self.validate(work)?;
        publication::result_digest(&("cma.capacity-recovery.result/v2", self, work))
    }

    // formal: core — Apply the exact immutable publication coordinates after receipt and digest validation. | BSON, digest and Layer 2 types | Validate the receipt, then project its coordinates. | agent_capacity_recovery::result_rules::recovery_publication_accepted
    pub fn require_publication(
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

    // formal: core — Apply the exact completion log rule before validating the original digest. | BSON, digest and Layer 2 types | Project the single status entry, then hash the original entries. Also decided by agent_log_storage::rollout_slots::rules::slot_fingerprint_matches. | agent_capacity_recovery::result_rules::recovery_result_log_matches
    pub fn require_logs(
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

    // formal: blocked — Project the original revision, through coordinate and time. | Rust String borrow | The stored time is borrowed unchanged. | recovery_result::recovery_result_requires_the_exact_completion_time
    fn facts(&self) -> RecoveryResultFacts<'_> {
        RecoveryResultFacts {
            revision: self.agent_revision,
            through: self.through_seq,
            published_at: &self.published_at,
        }
    }
}

// formal: blocked — Project the immutable receipt without interpreting its values. | Rust String borrow | The four numbers are copied and the time is borrowed unchanged. | recovery_result::recovery_result_checks_the_exact_immutable_publication
pub fn publication_values(receipt: &Publication) -> RecoveryPublication<'_> {
    RecoveryPublication {
        expected_revision: receipt.expected_revision,
        result_revision: receipt.result_revision,
        expected_seq: receipt.expected_seq,
        last_seq: receipt.last_seq,
        appended_at: &receipt.appended_at,
    }
}

// formal: blocked — Project the four domain phases to their exact rule tags. | Layer 2 phase type | The shared type is outside this proof; each phase maps to the tag of the same name. | recovery_result::every_domain_phase_keeps_its_own_tag
pub fn result_phase(phase: RecoveryPhase) -> ResultPhase {
    match phase {
        RecoveryPhase::Admitted => ResultPhase::Admitted,
        RecoveryPhase::Attaching => ResultPhase::Attaching,
        RecoveryPhase::Completed => ResultPhase::Completed,
        RecoveryPhase::Superseded => ResultPhase::Superseded,
    }
}
