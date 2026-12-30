//! Admission of retained generation descriptors and publication intent records.

use crate::enforcement::exact_bytes;
use cma_runtime_wire::runtime_ledger_maintenance::valid_sha256;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_descriptor_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LEGACY_VERSION: u8 = 2;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const LIVE_VERSION: u8 = 4;

// Rule — Admit the live descriptor envelope only at the fresh intent version and without a predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == sealed_fresh_intent_rule(envelope, target, predecessor, digest),
))]
pub fn sealed_fresh_intent(
    envelope: u8,
    target: u8,
    predecessor: Option<u64>,
    digest: &str,
) -> bool {
    envelope == 1 && target == LIVE_VERSION && predecessor.is_none() && valid_sha256(digest)
}

// Rule — Permit an unsealed descriptor only at the historical intent version.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == historical_fresh_intent_rule(target),
))]
pub fn historical_fresh_intent(target: u8) -> bool {
    target == LEGACY_VERSION
}

// Rule — Require conversion envelope version one, an original predecessor and a well-formed target digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == conversion_intent_rule(envelope, predecessor, digest),
))]
pub fn conversion_intent(envelope: u8, predecessor: Option<u64>, digest: &str) -> bool {
    envelope == 1 && predecessor.is_some() && valid_sha256(digest)
}

// Rule — Recognize precisely the legacy and live descriptor versions.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_version_rule(version),
))]
pub fn descriptor_version(version: u8) -> bool {
    matches!(version, LEGACY_VERSION | LIVE_VERSION)
}

// Rule — A predecessor must belong to the live format and its generation must be within the retained lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_predecessor_rule(version, born, current, generation, digest),
))]
pub fn descriptor_predecessor(
    version: u8,
    born: u64,
    current: u64,
    generation: u64,
    digest: &str,
) -> bool {
    version == LIVE_VERSION && born <= generation && generation <= current && valid_sha256(digest)
}

// Rule — Keep a retained intent only if its original bytes exactly match the encoded form.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == exact_intent_encoding_rule(observed@, encoded@),
))]
pub fn exact_intent_encoding(observed: &[u8], encoded: &[u8]) -> bool {
    let equal = exact_bytes(observed, encoded);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if equal {
            assert(observed@ =~= encoded@);
        }
    }
    equal
}

// Rule — Compare the generation of an unused historical ledger with its original descriptor birth.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == historical_generation_rule(observed, born),
))]
pub fn historical_generation_matches(observed: u64, born: u64) -> bool {
    observed == born
}

// Rule — Require the Runtime mutation ledger's retained SQLite application identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_application_rule(observed),
))]
pub fn descriptor_application_matches(observed: i64) -> bool {
    observed == 0x434d4132
}

// Rule — Require the database format to carry the exact descriptor version.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_database_version_rule(observed, version),
))]
pub fn descriptor_database_version_matches(observed: i64, version: u8) -> bool {
    observed == i64::from(version)
}

// Rule — Qualify readback only when its generation is at or after descriptor birth.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_generation_floor_rule(observed, born),
))]
pub fn descriptor_generation_at_least_birth(observed: u64, born: u64) -> bool {
    observed >= born
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DescriptorIdentity<'a> {
    pub sandbox: &'a str,
    pub home: &'a str,
    pub admission: &'a str,
    pub pages: u32,
}

// Rule — Require the installed Sandbox, Home, admission and capacity and a birth in the current lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_identity_rule(observed, expected, born, current),
))]
pub fn descriptor_identity_matches(
    observed: DescriptorIdentity<'_>,
    expected: DescriptorIdentity<'_>,
    born: u64,
    current: u64,
) -> bool {
    observed.sandbox == expected.sandbox
        && observed.home == expected.home
        && observed.admission == expected.admission
        && observed.pages == expected.pages
        && 0 < born
        && born <= current
}

// Rule — Require the original store text to match the canonical text returned by the UUID parser.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_store_spelling_rule(original, rendered),
))]
pub fn descriptor_store_spelling_matches(original: &str, rendered: Option<&str>) -> bool {
    match rendered {
        Some(rendered) => original == rendered,
        None => false,
    }
}

// Rule — Match the same number of components and their exact values.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == descriptor_path_rule(observed@, expected@),
))]
pub fn descriptor_path_matches(
    observed: &[crate::filesystem_rules::PathPart<'_>],
    expected: &[crate::filesystem_rules::PathPart<'_>],
) -> bool {
    observed.len() == expected.len()
        && crate::filesystem_rules::path_components_equal(observed, 0, expected, 0, observed.len())
}
