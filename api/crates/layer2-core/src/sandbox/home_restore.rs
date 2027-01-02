//! Reader preparation for explicit home replacement. No restore admission or writer.
use cma_sandbox_domain::home_restore_custody::SandboxHomeRestoreEvidenceKind as RestoreEvidenceKind;
use cma_sandbox_domain::retained_home_callers::{
    checked_restore_receipt, checked_restore_receipt_header, checked_retained_pair,
    restore_receipt_rosters_valid, RestoreReceiptHeader, RestoreReceiptRosters, RestoredHomeRecord,
};
use cma_sandbox_domain::retained_home_validation::{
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
    // formal: no decision — Pass the original restore fields to cma_sandbox_domain::retained_home_callers::checked_restore_receipt, then validate its selected receipt. Case sandbox::home_restore::tests::retained_present_or_unbound_pin_requires_the_exact_observed_generation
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
        let receipt = checked_restore_receipt(
            RestoredHomeRecord {
                restore: &self.restore_id,
                backup: &self.backup_id,
                operation: &self.operation_id,
                requester: self.requested_by.as_str(),
                key: &self.key_sha256,
                requested_at: seconds_from_rfc3339(&self.requested_at),
                observed_at: seconds_from_rfc3339(&self.evidence.observed_at),
                observed,
                attested,
                evidence: kind,
            },
            self.receipt.as_ref(),
            invalid(),
        )?;
        if let Some(receipt) = receipt {
            receipt.validate()?;
        }
        Ok(())
    }
}

impl SandboxHomeRestoreReceipt {
    // formal: no decision — Borrow the original receipt observations for cma_sandbox_domain::retained_home_callers::checked_restore_receipt_header and cma_sandbox_domain::retained_home_callers::restore_receipt_rosters_valid. Case sandbox::home_restore::tests::restore_validation_refuses_invalid_digests_timestamps_and_overlapping_coverage
    fn validate(&self) -> Result<(), SandboxModelError> {
        let source = checked_restore_receipt_header(
            RestoreReceiptHeader {
                inventory: &self.inventory_sha256,
                home: &self.home_identity,
                generation: self.source_generation,
                restored_to: seconds_from_rfc3339(&self.restored_to),
                completed_at: seconds_from_rfc3339(&self.completed_at),
            },
            self,
            invalid(),
        )?;
        let rosters = RestoreReceiptRosters {
            covered_agents: &source
                .covered_agents
                .iter()
                .map(AgentId::as_str)
                .collect::<Vec<_>>(),
            uncovered_agents: &source
                .uncovered_agents
                .iter()
                .map(AgentId::as_str)
                .collect::<Vec<_>>(),
            missing_workspaces: &source
                .missing_workspaces
                .iter()
                .map(WorkspaceId::as_str)
                .collect::<Vec<_>>(),
            missing_worktrees: &source
                .missing_worktrees
                .iter()
                .map(WorktreeId::as_str)
                .collect::<Vec<_>>(),
            removed_agent_homes: &source
                .removed_agent_homes
                .iter()
                .map(AgentId::as_str)
                .collect::<Vec<_>>(),
            removed_worktrees: &source
                .removed_worktrees
                .iter()
                .map(WorktreeId::as_str)
                .collect::<Vec<_>>(),
        };
        if !restore_receipt_rosters_valid(rosters) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl super::Sandbox {
    // formal: no decision — Validate the original restore, then walk its stored history. Bind each original receipt through cma_sandbox_domain::retained_home_callers::checked_retained_pair and use cma_sandbox_domain::retained_home_validation::superseded_home_header and cma_sandbox_domain::retained_home_validation::superseded_home_authority. Case sandbox::home_restore::tests::superseded_home_refuses_wrong_identity_generation_and_duplicates
    pub(super) fn validate_home_restore(&self) -> Result<(), SandboxModelError> {
        let lifecycle = &self.lifecycle;
        if let Some(restore) = &lifecycle.home_restore {
            restore.validate()?;
        }
        let current = lifecycle.home.as_ref().and_then(SandboxHome::attachment);
        let current_location = current.as_ref().map(attachment_location);
        let mut previous = Vec::new();
        for old in &lifecycle.superseded_homes {
            let ((), receipt) = checked_retained_pair(
                old.home.validate(&self.id),
                old.home.receipt.as_ref(),
                invalid(),
            )?;
            let attachment = layer3_adapter::HomeVolumeAttachment {
                request: old.home.request.clone(),
                receipt: receipt.clone(),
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
