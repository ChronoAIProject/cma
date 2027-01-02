//! A permanent archive requirement survives flag changes and worker restarts.
//! Only the archive coordinator may add or complete it; ordinary saves preserve it.
use cma_sandbox_domain::retained_checkpoint_validation::retirement_archive_digests;
use cma_sandbox_domain::retained_home_callers::{
    checked_archive_receipt, checked_archive_status, RetirementArchiveHeader,
};
use serde::{Deserialize, Serialize};

use super::{Sandbox, SandboxModelError};
#[cfg(test)]
use super::SandboxStatus;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementArchiveReceipt {
    pub manifest_sha256: String,
    pub custody_sha256: String,
    pub verification_sha256: String,
}

impl RetirementArchiveReceipt {
    // formal: no decision — Forward the three original receipt digests to cma_sandbox_domain::retained_checkpoint_validation::retirement_archive_digests. Case sandbox::retirement_archive::tests::archive_validation_rejects_noncanonical_uuid_and_each_invalid_receipt_digest
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if retirement_archive_digests(
            &self.manifest_sha256,
            &self.custody_sha256,
            &self.verification_sha256,
        ) {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetirementArchiveRequirement {
    pub format: u32,
    pub operation_id: String,
    pub plan_sha256: String,
    pub source_sha256: String,
    pub exclusion_sha256: String,
    /// None is a durable non-destructive hold, never an expired lease.
    pub verified: Option<RetirementArchiveReceipt>,
}

impl RetirementArchiveRequirement {
    // formal: no decision — Parse the original UUID and pass the exact package to cma_sandbox_domain::retained_home_callers::checked_archive_receipt, then validate its selected receipt. Case sandbox::retirement_archive::tests::archive_validation_rejects_noncanonical_uuid_and_each_invalid_receipt_digest
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let operation = uuid::Uuid::parse_str(&self.operation_id).map_err(|_| invalid())?;
        let verified = checked_archive_receipt(
            RetirementArchiveHeader {
                format: self.format,
                operation_is_nil: operation.is_nil(),
                operation: &self.operation_id,
                canonical_operation: &operation.to_string(),
                digests: [&self.plan_sha256, &self.source_sha256, &self.exclusion_sha256],
            },
            self.verified.as_ref(),
            invalid(),
        )?;
        if let Some(receipt) = verified {
            receipt.validate()?;
        }
        Ok(())
    }
}

impl Sandbox {
    pub fn retirement_archive_pending(&self) -> bool {
        self.lifecycle
            .retirement_archive
            .as_ref()
            .is_some_and(|gate| gate.verified.is_none())
    }

    // formal: no decision — Pass the original optional archive validation and phase to cma_sandbox_domain::retained_home_callers::checked_archive_status. Case sandbox::retirement_archive::tests::hold_survives_roundtrip_and_refuses_retirement_and_ordinary_saves
    pub fn validate_retirement_archive(&self) -> Result<(), SandboxModelError> {
        checked_archive_status(
            self.status,
            self.lifecycle
                .retirement_archive
                .as_ref()
                .map(|gate| (gate.validate(), gate.verified.is_some())),
            invalid(),
        )
    }

    /// The supported coordinator writes its two transitions directly with a
    /// revision CAS and immutable evidence. Other persistence cannot clear,
    /// manufacture or replace a requirement/receipt, even when disabled.
    pub fn validate_retirement_archive_successor(
        &self,
        next: &Self,
    ) -> Result<(), SandboxModelError> {
        if self.lifecycle.retirement_archive != next.lifecycle.retirement_archive
            || self.retirement_archive_pending()
        {
            return Err(invalid());
        }
        next.validate_retirement_archive()
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("permanent retirement archive requirement is invalid or held")
}

#[cfg(test)]
#[path = "retirement_archive_tests.rs"]
mod tests;
