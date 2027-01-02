//! Admission decisions for the original recorded native pool and Claim.

use cma_runtime_wire::{
    agent_sandbox::model::{dns_label, dns_label_list},
    home_volume::{HomeVolumeMode, HomeVolumePolicy},
    provider_finality::digest,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pool_model_admission_spec.rs");

// Rule — Match only the exact runtime contract or bootstrap label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_model_label_result(observed, required, result)))]
pub fn pool_model_label_matches(observed: Option<&str>, required: &str) -> bool {
    matches!(observed, Some(label) if label == required)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordedPoolAdmission {
    CheckCurrent,
    Accept,
    Refuse,
}

// Rule — Contract 3 replays with bootstrap 1; every other label uses current admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recorded_pool_admission_result(contract, bootstrap, result)))]
pub fn recorded_pool_admission(
    contract: Option<&str>,
    bootstrap: Option<&str>,
) -> RecordedPoolAdmission {
    if !pool_model_label_matches(contract, "3") {
        RecordedPoolAdmission::CheckCurrent
    } else if pool_model_label_matches(bootstrap, "1") {
        RecordedPoolAdmission::Accept
    } else {
        RecordedPoolAdmission::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolHomeAdmission {
    CanaryNeedsFullHome,
    MissingFullHomeLabel,
    Accepted,
}

// Rule — Refuse a canary with the wrong Home layout before checking the full-Home image label.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_home_admission_result(canary, mode, observed, required, result)))]
pub fn pool_home_admission(
    canary: bool,
    mode: HomeVolumeMode,
    observed: Option<&str>,
    required: &str,
) -> PoolHomeAdmission {
    let full = matches!(mode, HomeVolumeMode::NativeVctFullHomeV2);
    if canary && !full {
        PoolHomeAdmission::CanaryNeedsFullHome
    } else if full && !pool_model_label_matches(observed, required) {
        PoolHomeAdmission::MissingFullHomeLabel
    } else {
        PoolHomeAdmission::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolEncodingAdmission {
    Unencodable,
    Oversized,
    Accepted,
}

// Rule — A serialization error refuses first; an encoded pool specification may occupy at most 64 KiB.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_encoding_admission_result(encoded, result)))]
pub fn pool_encoding_admission<E>(encoded: Result<usize, E>) -> PoolEncodingAdmission {
    match encoded {
        Err(_) => PoolEncodingAdmission::Unencodable,
        Ok(bytes) if bytes > 64 * 1024 => PoolEncodingAdmission::Oversized,
        Ok(_) => PoolEncodingAdmission::Accepted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolImageAdmission {
    Unpinned,
    InvalidSpec,
    Accepted,
}

// Rule — Inspect every image URI character for whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_model_whitespace_result(uri@, result)))]
pub fn pool_model_uri_has_whitespace(uri: &str) -> bool {
    let mut scalars = uri.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant pool_model_clean_prefix(uri@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len(),
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return false;
        };
        if scalar.is_whitespace() {
            return true;
        }
    }
}

// Rule — Require an original repository and digest before checking image text, resources and storage labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_image_admission_result(uri, pinned, cpu, memory, home, result)))]
pub fn pool_image_admission(
    uri: &str,
    pinned: Option<(&str, &str)>,
    cpu: u32,
    memory: u32,
    home: &HomeVolumePolicy,
) -> PoolImageAdmission {
    let Some((repository, image_digest)) = pinned else {
        return PoolImageAdmission::Unpinned;
    };
    if repository.as_bytes().is_empty() || !digest(image_digest) || uri.as_bytes().len() > 2048 {
        return PoolImageAdmission::InvalidSpec;
    }
    let has_whitespace = pool_model_uri_has_whitespace(uri);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(pool_model_whitespace_result(uri@, true) == has_whitespace);
    }
    if has_whitespace
        || cpu == 0
        || cpu > 1_048_576
        || memory == 0
        || memory > 1_048_576
        || !dns_label(&home.storage_class)
        || (matches!(home.mode, HomeVolumeMode::LegacySnapshot) && !dns_label(&home.template_name))
    {
        PoolImageAdmission::InvalidSpec
    } else {
        PoolImageAdmission::Accepted
    }
}

// Rule — Both original Home policies must match in all five fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_home_policy_matches_result(left, right, result)))]
pub fn pool_home_policy_matches(left: &HomeVolumePolicy, right: &HomeVolumePolicy) -> bool {
    matches!(
        (left.mode, right.mode),
        (
            HomeVolumeMode::LegacySnapshot,
            HomeVolumeMode::LegacySnapshot
        ) | (
            HomeVolumeMode::NativeVctEmptyV1,
            HomeVolumeMode::NativeVctEmptyV1
        ) | (
            HomeVolumeMode::NativeVctFullHomeV2,
            HomeVolumeMode::NativeVctFullHomeV2
        )
    ) && left.capacity_gib == right.capacity_gib
        && left.storage_class.as_str() == right.storage_class.as_str()
        && left.template_name.as_str() == right.template_name.as_str()
        && left.template_generation.as_str() == right.template_generation.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PoolClaimAdmission<'a> {
    pub generation: u64,
    pub request_home: &'a HomeVolumePolicy,
    pub template_home: &'a HomeVolumePolicy,
    pub config_digest: &'a str,
    pub service_account: &'a str,
    pub runtime_class: Option<&'a str>,
    pub pull_secrets: &'a [String],
    pub resource_labels: &'a [&'a str],
}

// Rule — Bind the original Claim to its policy, configuration and every declared identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_claim_admission_result(fields, result)))]
pub fn pool_claim_admission_allowed(fields: PoolClaimAdmission<'_>) -> bool {
    if fields.generation == 0
        || !pool_home_policy_matches(fields.request_home, fields.template_home)
        || !digest(fields.config_digest)
        || !dns_label(fields.service_account)
        || match fields.runtime_class {
            Some(class) => !dns_label(class),
            None => false,
        }
    {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            pool_claim_binding_valid(fields),
            index <= fields.pull_secrets.len(),
            forall |i: int| 0 <= i < index ==>
                dns_label_rule(vstd::utf8::encode_utf8((#[trigger] fields.pull_secrets@[i])@)),
        decreases fields.pull_secrets.len() - index,
    ))]
    while index < fields.pull_secrets.len() {
        if !dns_label(fields.pull_secrets[index].as_str()) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!dns_label_rule(vstd::utf8::encode_utf8(fields.pull_secrets@[index as int]@)));
            }
            return false;
        }
        index += 1;
    }
    fields.resource_labels.len() == 4 && dns_label_list(fields.resource_labels)
}
