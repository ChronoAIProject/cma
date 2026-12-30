//! A permanent archive requirement survives flag changes and worker restarts.
//! Only the archive coordinator may add or complete it; ordinary saves preserve it.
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
    // formal: blocked — uuid::Uuid parses and renders the operation ID for retirement_archive_requirement_rule.
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        let canonical_operation = uuid::Uuid::parse_str(&self.operation_id)
            .ok()
            .map(|operation| operation.to_string());
        let receipt = self.verified.as_ref().map(|receipt| {
            (
                receipt.manifest_sha256.as_str(),
                receipt.custody_sha256.as_str(),
                receipt.verification_sha256.as_str(),
            )
        });
        if retirement_archive_requirement_allowed(
            self.format,
            &self.operation_id,
            canonical_operation.as_deref(),
            (
                &self.plan_sha256,
                &self.source_sha256,
                &self.exclusion_sha256,
            ),
            receipt,
        ) {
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

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_archive_requirement_rule(format, operation, canonical_operation, inputs, receipt, allowed)))]
pub fn retirement_archive_requirement_allowed(
    format: u32,
    operation: &str,
    canonical_operation: Option<&str>,
    inputs: (&str, &str, &str),
    receipt: Option<(&str, &str, &str)>,
) -> bool {
    let Some(canonical_operation) = canonical_operation else {
        return false;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("00000000-0000-0000-0000-000000000000");
    }
    format == 1
        && canonical_operation == operation
        && operation != "00000000-0000-0000-0000-000000000000"
        && valid_retirement_archive_digests(inputs.0, inputs.1, inputs.2)
        && match receipt {
            Some((manifest, custody, verification)) => {
                valid_retirement_archive_digests(manifest, custody, verification)
            }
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

// formal: no decision — Return the fixed typed archive refusal.
pub fn invalid_retirement_archive() -> SandboxModelError {
    SandboxModelError::invalid_value("permanent retirement archive requirement is invalid or held")
}
