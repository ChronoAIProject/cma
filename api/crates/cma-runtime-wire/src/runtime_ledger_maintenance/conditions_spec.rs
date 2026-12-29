use super::ledger_hex::ledger_hex_rule as lower_hex_rule;
use crate::bounded_text::bounded_text_rule;
use crate::canonical_uuid::canonical_uuid_rule;
use crate::runtime_status::home_identity_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub open spec fn binding_validation_rule(binding: &BindingFields<'_>) -> Result<(), LedgerBindingRefusal> {
    let valid = {
        &&& binding.format@ == "runtime-ledger-binding-v1"@
        &&& bounded_text_rule(binding.sandbox_id@, 256, true)
        &&& bounded_text_rule(binding.maintenance_id@, 256, true)
        &&& home_identity_rule(binding.home_identity.spec_bytes())
        &&& lower_hex_rule(binding.boot_id.spec_bytes(), 32)
        &&& canonical_uuid_rule(binding.archive_id.spec_bytes())
        &&& 0 < binding.generation
        &&& 0 < binding.maintenance_epoch
        &&& 0 < binding.sandbox_revision
        &&& lower_hex_rule(binding.roots_sha256.spec_bytes(), 64)
        &&& lower_hex_rule(binding.candidate_sha256.spec_bytes(), 64)
        &&& lower_hex_rule(binding.recovery_sha256.spec_bytes(), 64)
        &&& lower_hex_rule(binding.exclusion_receipt_sha256.spec_bytes(), 64)
    };
    if valid { Ok(()) } else { Err(LedgerBindingRefusal::InvalidEvidence) }
}
}

verus! {
#[verifier::prophetic]
pub open spec fn binding_comparison_ready<E: FnOnce() -> bool>(
    binding: BindingFields<'_>, accepted: BindingFields<'_>, same_value: E,
) -> bool {
    binding_validation_rule(&binding).is_ok() && binding_validation_rule(&accepted).is_ok()
        ==> same_value.requires(())
}

#[verifier::prophetic]
pub open spec fn binding_comparison_rule<E: FnOnce() -> bool>(
    binding: BindingFields<'_>, accepted: BindingFields<'_>, same_value: E,
    result: Result<(), LedgerBindingRefusal>,
) -> bool {
    if binding_validation_rule(&binding).is_err() || binding_validation_rule(&accepted).is_err() {
        result == Err(LedgerBindingRefusal::InvalidEvidence)
    } else {
        same_value.ensures((), true) && result == Ok(())
            || same_value.ensures((), false) && result == Err(LedgerBindingRefusal::BindingChanged)
    }
}

pub open spec fn binding_field_rule(value: &str, field: BindingTextField) -> Result<(), &'static str> {
    let accepted = match field {
        BindingTextField::Format => value@ == "runtime-ledger-binding-v1"@,
        BindingTextField::Identity => bounded_text_rule(value@, 256, true),
        BindingTextField::Home => home_identity_rule(value.spec_bytes()),
        BindingTextField::Boot => lower_hex_rule(value.spec_bytes(), 32),
        BindingTextField::Digest => lower_hex_rule(value.spec_bytes(), 64),
        BindingTextField::Archive => canonical_uuid_rule(value.spec_bytes()),
    };
    if accepted { Ok(()) } else { Err("invalid ledger binding field") }
}

pub open spec fn binding_revision_rule(value: u64) -> Result<u64, &'static str> {
    if 0 < value { Ok(value) } else { Err("ledger revision must be positive") }
}

pub open spec fn binding_artifact_size_rule(length: usize) -> bool {
    length <= 8192
}
}
