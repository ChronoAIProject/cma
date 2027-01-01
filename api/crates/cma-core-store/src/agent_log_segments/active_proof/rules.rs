#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Validate the plain persisted certificate fields before comparing its checksum.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures certificate_header_matches(
    certificate_agent, head_agent, format_version, generic_binary, leaf_bytes, active_count,
    agent_revision, valid,
)))]
pub fn certificate_header_is_valid(
    certificate_agent: &str,
    head_agent: &str,
    format_version: i64,
    generic_binary: bool,
    leaf_bytes: usize,
    active_count: i64,
    agent_revision: i64,
) -> bool {
    if certificate_agent != head_agent || format_version != 1 || !generic_binary {
        return false;
    }
    let observed = leaf_bytes as u128;
    let expected = active_count as i128 * 32;
    let observed_fits = observed <= i64::MAX as u128;
    let expected_fits = (i64::MIN as i128) <= expected && expected <= (i64::MAX as i128);
    let width_matches = if observed_fits && expected_fits {
        observed as i128 == expected
    } else {
        !observed_fits && !expected_fits
    };
    width_matches && agent_revision >= 1
}

// Rule — Preserve the unsigned revision throughout the signed BSON range.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_certificate_revision_rule(revision, result)))]
pub fn signed_agent_revision(revision: u64) -> Option<i64> {
    if revision > i64::MAX as u64 {
        return None;
    }
    Some(revision as i64)
}

// Rule — Require the stored digest to have the canonical binary tag and exact checksum bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures active_certificate_digest_rule(generic, stored@, expected@, matches)))]
pub fn certificate_digest_matches(generic: bool, stored: &[u8], expected: &[u8]) -> bool {
    if !generic || stored.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= stored.len(), stored.len() == expected.len(), generic,
            forall|i: int| 0 <= i < index ==> #[trigger] stored@[i] == expected@[i],
        decreases stored.len() - index,
    ))]
    while index < stored.len() {
        if stored[index] != expected[index] {
            return false;
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(stored@ =~= expected@);
    }
    true
}
