use cma_runtime_wire::provider_finality::identifier;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deployment_metadata_policy_spec.rs");

/// Provider labels preserve the exact text and require a canonical bounded UTF-8 identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures metadata_text_rule(text, bound, valid)))]
pub fn metadata_text_valid(text: &str, bound: usize) -> bool {
    text.len() <= bound && identifier(text)
}

// Rule — Parse the canonical positive decimal generation within the unsigned range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures metadata_generation_rule(bytes@, result)))]
pub fn metadata_generation(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes[0] == b'0' {
        return None;
    }
    let mut value = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            value as int == decimal_bytes_value(bytes@.take(index as int)),
            bytes@.len() > 0, bytes@[0] != b'0',
            forall |i: int| 0 <= i < index ==> ascii_decimal_byte(#[trigger] bytes@[i]),
    ))]
    for index in 0..bytes.len() {
        let digit = bytes[index];
        if !digit.is_ascii_digit() {
            return None;
        }
        let next = (value as u128) * 10 + u128::from(digit - b'0');
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(bytes@.take((index + 1) as int).drop_last() =~= bytes@.take(index as int));
            assert(decimal_bytes_value(bytes@.take((index + 1) as int)) == next);
        }
        if next > u128::from(u64::MAX) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn decimal_prefix_bound(bytes: Seq<u8>, size: int)
                    requires 0 <= size <= bytes.len(), ascii_decimal_sequence(bytes),
                    ensures 0 <= decimal_bytes_value(bytes.take(size)) <= decimal_bytes_value(bytes),
                    decreases bytes.len(),
                {
                    if bytes.len() as int == size {
                        assert(bytes.take(size) =~= bytes);
                        if size > 0 {
                            decimal_prefix_bound(bytes.drop_last(), size - 1);
                        }
                    } else {
                        decimal_prefix_bound(bytes.drop_last(), size);
                        decimal_prefix_bound(bytes.drop_last(), bytes.len() - 1);
                        assert(bytes.drop_last().take(size) =~= bytes.take(size));
                    }
                }
                if ascii_decimal_sequence(bytes@) {
                    decimal_prefix_bound(bytes@, (index + 1) as int);
                }
            }
            return None;
        }
        value = next as u64;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(bytes@.take(bytes@.len() as int) =~= bytes@); }
    if value > 0 {
        Some(value)
    } else {
        None
    }
}


/// The original absolute path admission rejects an empty or relative path and
/// every embedded NUL, including the final byte.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures absolute_deployment_path_rule(path@, valid)))]
pub fn absolute_deployment_path(path: &[u8]) -> bool {
    if path.is_empty() || path[0] != b'/' {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= path.len(), path.len() > 0, path@[0] == 47u8,
            forall|i:int| 0 <= i < index ==> (#[trigger] path@[i]) != 0u8,
        decreases path.len() - index,
    ))]
    while index < path.len() {
        if path[index] == 0 {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeploymentSpecAdmission {
    InvalidSandbox,
    InvalidCapacity,
    InvalidPaths,
    Accepted,
}

/// Return the first refusal over the original sandbox, capacity and path fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deployment_spec_admission_rule(sandbox, cpu, memory, home@, supervisor@, result)))]
pub fn deployment_spec_admission(sandbox: &str, cpu: u32, memory: u32, home: &[u8], supervisor: &[u8]) -> DeploymentSpecAdmission {
    if !metadata_text_valid(sandbox, 256) {
        return DeploymentSpecAdmission::InvalidSandbox;
    }
    if !super::deployment_policy::positive_capacity(cpu, memory) {
        return DeploymentSpecAdmission::InvalidCapacity;
    }
    if !absolute_deployment_path(home) || !absolute_deployment_path(supervisor) {
        return DeploymentSpecAdmission::InvalidPaths;
    }
    DeploymentSpecAdmission::Accepted
}

/// Exclude only the two original volatile provider metadata keys from the fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(include => ensures fingerprint_metadata_included_rule(name, include)))]
pub fn fingerprint_metadata_included(name: &str) -> bool {
    name != "cma/control-plane" && name != "cma/runtime-allocation-key"
}

/// Correlate the supplied provider image identity with the actual rendered digest.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures image_identity_matches_rule(recorded, rendered, matches)))]
pub fn image_identity_matches(recorded: &str, rendered: &str) -> bool {
    recorded == rendered
}

/// Preserve the original saturated 64-bit length encoding input.
#[cfg_attr(verus_keep_ghost, verus_spec(encoded => ensures deployment_hash_length_rule(length, encoded)))]
pub fn deployment_hash_length(length: usize) -> u64 {
    if (length as u128) > u64::MAX as u128 { u64::MAX } else { length as u64 }
}

/// The fingerprint prefixes an absent timeout with zero and a present timeout with one.
#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures deployment_hash_timeout_rule(timeout, frame)))]
pub fn deployment_hash_timeout(timeout: Option<u64>) -> (u8, Option<u64>) {
    match timeout {
        Some(timeout) => (1, Some(timeout)),
        None => (0, None),
    }
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MetadataField {
    Sandbox,
    Specification,
    Image,
    Contract,
    Generation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProviderMetadataRefusal {
    Missing(MetadataField),
    Invalid(MetadataField),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ProviderMetadataView<'a> {
    pub sandbox: &'a str,
    pub specification: &'a str,
    pub image: &'a str,
    pub contract: &'a str,
    pub generation: u64,
}

// Rule — Preserve the first missing or invalid field and return every actual
// retained identity field, with generation parsed only after the other labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires provider_metadata_lookup_defined(lookup),
    ensures provider_metadata_admission_rule(lookup, result),
))]
pub fn provider_metadata_admission<'a>(
    lookup: impl Fn(MetadataField) -> Option<&'a str>,
) -> Result<ProviderMetadataView<'a>, ProviderMetadataRefusal> {
    use MetadataField::*;
    use ProviderMetadataRefusal::*;
    let sandbox = match lookup(Sandbox) {
        Some(value) if cma_runtime_wire::has_non_whitespace(value) => value,
        _ => return Err(Missing(Sandbox)),
    };
    if !metadata_text_valid(sandbox, 256) {
        return Err(Invalid(Sandbox));
    }
    let specification = match lookup(Specification) {
        Some(value) if cma_runtime_wire::has_non_whitespace(value) => value,
        _ => return Err(Missing(Specification)),
    };
    if !cma_runtime_wire::valid_home_identity(specification) {
        return Err(Invalid(Specification));
    }
    let image = match lookup(Image) {
        Some(value) if cma_runtime_wire::has_non_whitespace(value) => value,
        _ => return Err(Missing(Image)),
    };
    if !cma_runtime_wire::valid_home_identity(image) {
        return Err(Invalid(Image));
    }
    let contract = match lookup(Contract) {
        Some(value) if cma_runtime_wire::has_non_whitespace(value) => value,
        _ => return Err(Missing(Contract)),
    };
    if !metadata_text_valid(contract, 64) {
        return Err(Invalid(Contract));
    }
    let generation = match lookup(Generation) {
        Some(value) if cma_runtime_wire::has_non_whitespace(value) => value,
        _ => return Err(Missing(Generation)),
    };
    let Some(generation) = metadata_generation(generation.as_bytes()) else {
        return Err(Invalid(Generation));
    };
    Ok(ProviderMetadataView { sandbox, specification, image, contract, generation })
}
