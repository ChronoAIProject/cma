//! Reader preparation for explicit home replacement. No restore admission or writer.
use cma_sandbox_domain::home_restore_custody::{
    restore_replacement_allowed, SandboxHomeRestoreEvidenceKind as RestoreEvidenceKind,
};
use cma_sandbox_domain::retained_home_validation::{
    restore_coverage_disjoint, restore_receipt_header, restore_record_valid, restore_roster_valid,
    superseded_home_authority, superseded_home_header,
};
use serde::{Deserialize, Serialize};

use super::{SandboxHome, SandboxModelError};
use crate::{AgentId, SubjectId, WorkspaceId, WorktreeId, seconds_from_rfc3339};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxHomeRestoreEvidenceKind {
    Gone,
    Deleting,
    Unbound,
    Present,
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHomeRestoreEvidence {
    pub kind: SandboxHomeRestoreEvidenceKind,
    pub observed_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed_storage_generation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHomeRestoreAttestation {
    pub storage_generation: String,
}

/// The pin survives worker handoff; completion retains the original evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHomeRestore {
    pub restore_id: String,
    pub backup_id: String,
    pub operation_id: String,
    pub requested_at: String,
    pub requested_by: SubjectId,
    pub key_sha256: String,
    pub evidence: SandboxHomeRestoreEvidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replace_existing_home: Option<SandboxHomeRestoreAttestation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<SandboxHomeRestoreReceipt>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHomeRestoreReceipt {
    pub inventory_sha256: String,
    pub restored_to: String,
    pub completed_at: String,
    pub home_identity: String,
    pub source_generation: u64,
    pub covered_agents: Vec<AgentId>,
    pub uncovered_agents: Vec<AgentId>,
    pub missing_workspaces: Vec<WorkspaceId>,
    pub missing_worktrees: Vec<WorktreeId>,
    pub removed_agent_homes: Vec<AgentId>,
    pub removed_worktrees: Vec<WorktreeId>,
}

/// Retain the full old allocation authority for later reviewed disposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxSupersededHome {
    pub restore_id: String,
    pub home: Box<SandboxHome>,
    pub home_identity: String,
    pub source_generation: u64,
    pub superseded_at: String,
}

impl SandboxHomeRestore {
    // formal: blocked — Check the recorded restore, its exact replacement attestation and then a present receipt. | clock parsing and cross-crate calls | cma_sandbox_domain::retained_home_validation::restore_record_valid and cma_sandbox_domain::home_restore_custody::restore_replacement_allowed. | sandbox::home_restore::tests::retained_present_or_unbound_pin_requires_the_exact_observed_generation
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let observed = self.evidence.observed_storage_generation.as_deref();
        let attested = self
            .replace_existing_home
            .as_ref()
            .map(|value| value.storage_generation.as_str());
        let kind = match self.evidence.kind {
            SandboxHomeRestoreEvidenceKind::Gone => RestoreEvidenceKind::Gone,
            SandboxHomeRestoreEvidenceKind::Deleting => RestoreEvidenceKind::Deleting,
            SandboxHomeRestoreEvidenceKind::Unbound => RestoreEvidenceKind::Unbound,
            SandboxHomeRestoreEvidenceKind::Present => RestoreEvidenceKind::Present,
            SandboxHomeRestoreEvidenceKind::Unreadable => RestoreEvidenceKind::Unreadable,
        };
        if !restore_record_valid(
            &self.restore_id,
            &self.backup_id,
            &self.operation_id,
            self.requested_by.as_str(),
            &self.key_sha256,
            seconds_from_rfc3339(&self.requested_at),
            seconds_from_rfc3339(&self.evidence.observed_at),
            observed,
            attested,
        ) || !restore_replacement_allowed(kind, attested, observed)
        {
            return Err(invalid());
        }
        if let Some(receipt) = &self.receipt {
            receipt.validate()?;
        }
        Ok(())
    }
}

impl SandboxHomeRestoreReceipt {
    // formal: blocked — Check the original receipt header, disjoint coverage and each retained roster. | clock parsing and typed roster projections | cma_sandbox_domain::retained_home_validation::restore_receipt_header, restore_coverage_disjoint and restore_roster_valid. | sandbox::home_restore::tests::restore_validation_refuses_invalid_digests_timestamps_and_overlapping_coverage
    fn validate(&self) -> Result<(), SandboxModelError> {
        if !restore_receipt_header(
            &self.inventory_sha256,
            &self.home_identity,
            self.source_generation,
            seconds_from_rfc3339(&self.restored_to),
            seconds_from_rfc3339(&self.completed_at),
        ) {
            return Err(invalid());
        }
        let covered = self
            .covered_agents
            .iter()
            .map(AgentId::as_str)
            .collect::<Vec<_>>();
        let uncovered = self
            .uncovered_agents
            .iter()
            .map(AgentId::as_str)
            .collect::<Vec<_>>();
        if !restore_coverage_disjoint(&covered, &uncovered)
            || !restore_roster_valid(&covered)
            || !restore_roster_valid(&uncovered)
            || !restore_roster_valid(
                &self
                    .missing_workspaces
                    .iter()
                    .map(WorkspaceId::as_str)
                    .collect::<Vec<_>>(),
            )
            || !restore_roster_valid(
                &self
                    .missing_worktrees
                    .iter()
                    .map(WorktreeId::as_str)
                    .collect::<Vec<_>>(),
            )
            || !restore_roster_valid(
                &self
                    .removed_agent_homes
                    .iter()
                    .map(AgentId::as_str)
                    .collect::<Vec<_>>(),
            )
            || !restore_roster_valid(
                &self
                    .removed_worktrees
                    .iter()
                    .map(WorktreeId::as_str)
                    .collect::<Vec<_>>(),
            )
        {
            return Err(invalid());
        }
        Ok(())
    }
}

impl super::Sandbox {
    // formal: blocked — Validate the restore, then each old Home and its exact recorded attachment in roster order. | attachment identity encoding and cross-crate calls | cma_sandbox_domain::retained_home_validation::superseded_home_header and superseded_home_authority. | sandbox::home_restore::tests::superseded_home_refuses_wrong_identity_generation_and_duplicates
    pub(super) fn validate_home_restore(&self) -> Result<(), SandboxModelError> {
        let lifecycle = &self.lifecycle;
        if let Some(restore) = &lifecycle.home_restore {
            restore.validate()?;
        }
        let current = lifecycle.home.as_ref().and_then(SandboxHome::attachment);
        let current_location = current.as_ref().map(attachment_location);
        let mut previous = Vec::new();
        for old in &lifecycle.superseded_homes {
            old.home.validate(&self.id)?;
            let attachment = layer3_adapter::HomeVolumeAttachment {
                request: old.home.request.clone(),
                receipt: old.home.receipt.clone().ok_or_else(invalid)?,
            };
            if !superseded_home_header(
                &old.restore_id,
                old.source_generation,
                lifecycle.runtime_generation_high_water,
                seconds_from_rfc3339(&old.superseded_at),
            ) || !superseded_home_authority(
                &old.home_identity,
                &attachment.identity().map_err(|_| invalid())?,
                attachment_location(&attachment),
                current_location,
                &previous,
            ) {
                return Err(invalid());
            }
            previous.push(old.home_identity.as_str());
        }
        Ok(())
    }
}

// formal: no decision — Borrow the original attachment location for the restore check. | sandbox::home_restore::tests::superseded_home_retains_original_authority_and_cannot_become_current_again
fn attachment_location(
    attachment: &layer3_adapter::HomeVolumeAttachment,
) -> (Option<&str>, &str, &str) {
    (
        attachment
            .request
            .scope
            .as_ref()
            .map(|scope| scope.as_str()),
        &attachment.receipt.storage_reference,
        &attachment.receipt.storage_generation,
    )
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home_restore")
}

#[cfg(test)]
#[path = "home_restore_tests.rs"]
mod tests;
