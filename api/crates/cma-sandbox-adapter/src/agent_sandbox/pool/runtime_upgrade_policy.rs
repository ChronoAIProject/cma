//! Correlation of an observed native member and request with the retained image upgrade.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("runtime_upgrade_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const HISTORICAL_POLICY_VERSION: u8 = 2;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETAINED_CONTRACT_VERSION: u8 = 3;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_upgrade_readback_rule(observed, retained, result)))]
pub fn runtime_upgrade_readback_matches(
    observed: (Option<&str>, u64, Option<&str>, Option<&str>),
    retained: (&str, u64, &str, &str),
) -> bool {
    let (uid, generation, image, request) = observed;
    let (expected_uid, minimum_generation, image_digest, request_digest) = retained;
    matches!(uid, Some(value) if value == expected_uid)
        && generation >= minimum_generation
        && matches!(image, Some(value) if value == image_digest)
        && (generation != minimum_generation
            || matches!(request, Some(value) if value == request_digest))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeUpgradeRequestCheck {
    Refuse,
    CompareOriginalRequest,
    AcceptLaterGeneration,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_upgrade_request_check_rule(observed, retained, current_contract, result)))]
pub fn runtime_upgrade_request_check(
    observed: (&str, u64, &str, Option<&str>),
    retained: (&str, u64, u8, Option<bool>),
    current_contract: &str,
) -> RuntimeUpgradeRequestCheck {
    let (image, generation, contract, journal) = observed;
    let (expected_image, minimum_generation, version, original_journal) = retained;
    let policy_matches = match (original_journal, version) {
        (None, _) => true,
        (Some(recovery), HISTORICAL_POLICY_VERSION) => {
            let expected = if recovery { "true" } else { "false" };
            contract == "3" && matches!(journal, Some(value) if value == expected)
        }
        (Some(_), RETAINED_CONTRACT_VERSION) => contract == current_contract && journal.is_none(),
        (Some(_), _) => false,
    };
    if image != expected_image || generation < minimum_generation || !policy_matches {
        RuntimeUpgradeRequestCheck::Refuse
    } else if generation == minimum_generation {
        RuntimeUpgradeRequestCheck::CompareOriginalRequest
    } else {
        RuntimeUpgradeRequestCheck::AcceptLaterGeneration
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_upgrade_envelope_rule(version, predecessor_version, native_home, result)))]
pub fn runtime_upgrade_envelope_matches(
    version: u8,
    predecessor_version: Option<&str>,
    native_home: bool,
) -> bool {
    native_home
        && match (version, predecessor_version) {
            (1, None) => true,
            (HISTORICAL_POLICY_VERSION | RETAINED_CONTRACT_VERSION, Some(predecessor)) => {
                !predecessor.is_empty()
            }
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_upgrade_operation_size_rule(value, result)))]
pub fn runtime_upgrade_operation_fits(value: &[u8]) -> bool {
    !value.is_empty() && value.len() <= 128
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_upgrade_lineage_rule(origin, generation, request_digests, previous, result)))]
pub fn runtime_upgrade_lineage_matches(
    origin: (&str, &str),
    generation: (u64, u64, u64),
    request_digests: (bool, bool),
    previous: (Option<bool>, &str, &str),
) -> bool {
    let (first, predecessor, successor) = generation;
    let (prior_digest, previous_image, first_image) = previous;
    origin.0 == origin.1
        && first <= predecessor
        && predecessor < successor
        && request_digests.0
        && request_digests.1
        && match prior_digest {
            Some(valid) => valid,
            None => previous_image == first_image,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_upgrade_annotation_size_rule(value, result)))]
pub fn runtime_upgrade_annotation_fits(value: &[u8]) -> bool {
    value.len() <= 8192
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_historical_request_rule(observed, retained, result)))]
pub fn stopped_historical_request_matches(
    observed: (&str, &str, u64),
    retained: (&str, u64),
) -> bool {
    let (contract, sandbox, generation) = observed;
    let (original_sandbox, initial_generation) = retained;
    contract == "3" && sandbox == original_sandbox && generation >= initial_generation
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stopped_historical_evidence_rule(observed, retained, result)))]
pub fn stopped_historical_evidence_matches(
    observed: (&str, Option<&str>),
    retained: (&str, &str),
) -> bool {
    let (fingerprint, member_digest) = observed;
    let (expected_fingerprint, expected_digest) = retained;
    fingerprint == expected_fingerprint
        && matches!(member_digest, Some(value) if value == expected_digest)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_policy_candidate_rule(native_home, static_network, template_network, result)))]
pub fn retired_policy_candidate(
    native_home: bool,
    static_network: bool,
    template_network: bool,
) -> bool {
    native_home && (static_network || !template_network)
}
