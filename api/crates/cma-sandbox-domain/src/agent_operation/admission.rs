use crate::binding::validation::valid_sha256;
use crate::SandboxModelError;
use cma_types::nonblank;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// Check approval ID length and spelling without changing the supplied ID.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_approval_id_rule(id, valid)))]
pub fn valid_operation_approval_id(id: &str) -> bool {
    nonblank(id)
        && id.as_bytes().len() <= 512
        && id.chars().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(allowed: bool => ensures allowed == approval_id_scalar(scalar)))]
            |scalar: char| scalar > '' && !(''..='').contains(&scalar),
        )
}

/// Admit the original approval identifier and the caller's decision together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_approval_admission_rule(
    id@, decision, &result
)))]
pub fn admit_operation_approval<Decision>(
    id: String,
    decision: Decision,
) -> Result<(String, Decision), SandboxModelError> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("agent.operation.intent"); }
    if !valid_operation_approval_id(id.as_str()) {
        return Err(SandboxModelError::InvalidValue {
            field: "agent.operation.intent",
        });
    }
    Ok((id, decision))
}

/// Check the persisted lowercase hexadecimal spelling of an operation digest.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures operation_digest_shape(digest, valid)))]
pub fn valid_operation_digest(digest: &str) -> bool {
    valid_sha256(digest)
}
