use super::lower_hex;
use super::{LedgerBindingRefusal, LEDGER_BINDING_FORMAT, MAX_LEDGER_BINDING_BYTES};
use crate::bounded_text::valid as bounded_text;
use crate::canonical_uuid::canonical_uuid;
use crate::valid_home_identity as home_identity;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conditions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BindingFields<'a> {
    pub format: &'a str,
    pub sandbox_id: &'a str,
    pub home_identity: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub roots_sha256: &'a str,
    pub archive_id: &'a str,
    pub maintenance_id: &'a str,
    pub maintenance_epoch: u64,
    pub sandbox_revision: u64,
    pub candidate_sha256: &'a str,
    pub recovery_sha256: &'a str,
    pub exclusion_receipt_sha256: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_validation_rule(&binding)))]
pub fn validate_binding(binding: BindingFields<'_>) -> Result<(), LedgerBindingRefusal> {
    if binding.format != LEDGER_BINDING_FORMAT
        || !bounded_text(binding.sandbox_id, 256, true)
        || !home_identity(binding.home_identity)
        || binding.generation == 0
        || !lower_hex(binding.boot_id, 32)
        || !lower_hex(binding.roots_sha256, 64)
        || !canonical_uuid(binding.archive_id)
        || !bounded_text(binding.maintenance_id, 256, true)
        || binding.maintenance_epoch == 0
        || binding.sandbox_revision == 0
        || !lower_hex(binding.candidate_sha256, 64)
        || !lower_hex(binding.recovery_sha256, 64)
        || !lower_hex(binding.exclusion_receipt_sha256, 64)
    {
        return Err(LedgerBindingRefusal::InvalidEvidence);
    }
    Ok(())
}

// Rule — Invalid evidence wins over a difference between otherwise valid bindings.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires binding_comparison_ready(binding, accepted, same_value),
    ensures binding_comparison_rule(binding, accepted, same_value, result),
))]
pub fn validate_binding_for(
    binding: BindingFields<'_>,
    accepted: BindingFields<'_>,
    same_value: impl FnOnce() -> bool,
) -> Result<(), LedgerBindingRefusal> {
    validate_binding(binding)?;
    validate_binding(accepted)?;
    if same_value() {
        Ok(())
    } else {
        Err(LedgerBindingRefusal::BindingChanged)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BindingTextField {
    Format,
    Identity,
    Home,
    Boot,
    Digest,
    Archive,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_field_rule(value, field)))]
pub fn check_field(value: &str, field: BindingTextField) -> Result<(), &'static str> {
    let accepted = match field {
        BindingTextField::Format => value == LEDGER_BINDING_FORMAT,
        BindingTextField::Identity => bounded_text(value, 256, true),
        BindingTextField::Home => home_identity(value),
        BindingTextField::Boot => lower_hex(value, 32),
        BindingTextField::Digest => lower_hex(value, 64),
        BindingTextField::Archive => canonical_uuid(value),
    };
    if accepted {
        Ok(())
    } else {
        Err("invalid ledger binding field")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_revision_rule(value)))]
pub fn check_revision(value: u64) -> Result<u64, &'static str> {
    if value == 0 {
        Err("ledger revision must be positive")
    } else {
        Ok(value)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == binding_artifact_size_rule(length)))]
pub fn binding_artifact_size_valid(length: usize) -> bool {
    length <= MAX_LEDGER_BINDING_BYTES
}
