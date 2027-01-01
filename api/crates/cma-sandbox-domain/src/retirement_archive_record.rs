//! A permanent archive requirement survives flag changes and worker restarts.
//! Only the archive coordinator may add or complete it; ordinary saves preserve it.
use cma_runtime_wire::canonical_uuid;
use serde::{Deserialize, Serialize};

use crate::binding::validation::valid_sha256;
use crate::status::SandboxStatus;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_archive_record_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RetirementArchiveReceipt {
    pub manifest_sha256: String,
    pub custody_sha256: String,
    pub verification_sha256: String,
}

impl RetirementArchiveReceipt {
    // formal: core — Pass the three digests and return the fixed refusal. | retirement_archive_record::valid_retirement_archive_digests
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if valid_retirement_archive_digests(
            &self.manifest_sha256,
            &self.custody_sha256,
            &self.verification_sha256,
        ) {
            Ok(())
        } else {
            Err(invalid_retirement_archive())
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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
    // formal: core — Forward the retained archive record to the checked validation. | retirement_archive_record::retirement_archive_record_valid
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if retirement_archive_record_valid(self) {
            Ok(())
        } else {
            Err(invalid_retirement_archive())
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retirement_archive_digests_rule(plan, source, exclusions, valid)))]
pub fn valid_retirement_archive_digests(plan: &str, source: &str, exclusions: &str) -> bool {
    valid_sha256(plan) && valid_sha256(source) && valid_sha256(exclusions)
}

/// Require a complete typed record and its own canonical non-nil operation ID.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_archive_requirement_rule(gate, allowed)))]
pub fn retirement_archive_record_valid(gate: &RetirementArchiveRequirement) -> bool {
    gate.format == 1
        && canonical_uuid(gate.operation_id.as_str())
        && valid_retirement_archive_digests(
            gate.plan_sha256.as_str(),
            gate.source_sha256.as_str(),
            gate.exclusion_sha256.as_str(),
        )
        && match &gate.verified {
            Some(receipt) => valid_retirement_archive_digests(
                receipt.manifest_sha256.as_str(),
                receipt.custody_sha256.as_str(),
                receipt.verification_sha256.as_str(),
            ),
            None => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_archive_status_rule(status, verified, allowed)))]
pub fn retirement_archive_status_allowed(status: SandboxStatus, verified: Option<bool>) -> bool {
    match (status, verified) {
        (_, None) | (SandboxStatus::Retiring, Some(_)) | (SandboxStatus::Retired, Some(true)) => {
            true
        }
        _ => false,
    }
}

/// A generic save cannot introduce, clear or alter archive custody, or proceed during a hold.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_archive_preservation_rule(current, next, allowed)))]
pub fn retirement_archive_preserved(
    current: Option<&RetirementArchiveRequirement>,
    next: Option<&RetirementArchiveRequirement>,
) -> bool {
    match (current, next) {
        (None, None) => true,
        (Some(current), Some(next)) => {
            let (Some(receipt), Some(new_receipt)) = (&current.verified, &next.verified) else {
                return false;
            };
            current.format == next.format
                && current.operation_id.as_str() == next.operation_id.as_str()
                && current.plan_sha256.as_str() == next.plan_sha256.as_str()
                && current.source_sha256.as_str() == next.source_sha256.as_str()
                && current.exclusion_sha256.as_str() == next.exclusion_sha256.as_str()
                && receipt.manifest_sha256.as_str() == new_receipt.manifest_sha256.as_str()
                && receipt.custody_sha256.as_str() == new_receipt.custody_sha256.as_str()
                && receipt.verification_sha256.as_str() == new_receipt.verification_sha256.as_str()
        }
        _ => false,
    }
}

/// Require exact preservation before validating the next archive against its Sandbox status.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_archive_save_rule(current, next, status, allowed)))]
pub fn retirement_archive_save_allowed(
    current: Option<&RetirementArchiveRequirement>,
    next: Option<&RetirementArchiveRequirement>,
    status: SandboxStatus,
) -> bool {
    if !retirement_archive_preserved(current, next) {
        return false;
    }
    match next {
        None => true,
        Some(gate) => {
            retirement_archive_record_valid(gate)
                && retirement_archive_status_allowed(status, Some(gate.verified.is_some()))
        }
    }
}

/// A retained archive is valid only with its original well-formed evidence and eligible status.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_archive_state_rule(gate, status, allowed)))]
pub fn retirement_archive_state_allowed(
    gate: Option<&RetirementArchiveRequirement>,
    status: SandboxStatus,
) -> bool {
    match gate {
        None => true,
        Some(gate) => {
            retirement_archive_record_valid(gate)
                && retirement_archive_status_allowed(status, Some(gate.verified.is_some()))
        }
    }
}

// formal: no decision — Return the fixed typed archive refusal.
pub fn invalid_retirement_archive() -> SandboxModelError {
    SandboxModelError::invalid_value("permanent retirement archive requirement is invalid or held")
}
