//! Persisted identity of the Claim and the members observed before cleanup.
use cma_runtime_wire::agent_sandbox::{model::dns_label, pool::claim::NativePoolClaim};
use serde::{Deserialize, Serialize};

use crate::native_authority::{cleanup_decision, ClaimField, CleanupRefusal};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_pool_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolMember {
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub pvc_uid: Option<String>,
    pub name: String,
    pub uid: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl NativePoolMember {
    // Rule — Preserve the given member name, pod UID and optional storage UID without swapping roles.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        cleanup_member_identity(name, identity, storage_identity, result)))]
    pub fn new(name: String, identity: String, storage_identity: Option<String>) -> Self {
        Self {
            pvc_uid: storage_identity,
            name,
            uid: identity,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct NativePoolCleanup<Request> {
    pub request: Request,
    pub claim: Option<NativePoolClaim<Request>>,
    pub members: Vec<NativePoolMember>,
}

/// The provider validates its own request and constructs its public rejection.
pub trait CleanupRequest: Eq {
    type Error;
    fn validate_request(&self) -> Result<(), Self::Error>;
    /// Include every equality field in fixed order with explicit option and sequence boundaries.
    fn authority_fields(&self) -> Vec<ClaimField<'_>>;
    fn rejected(detail: &'static str) -> Self::Error;
}

impl<Request: CleanupRequest> NativePoolCleanup<Request> {
    // formal: core — The provider validates the current request and supplies fields to native_authority::cleanup_decision. | provider request port | The caller maps each refusal to its existing provider error. | native_authority::cleanup_decision
    pub fn validate(&self) -> Result<(), Request::Error> {
        self.request.validate_request()?;
        let recorded = self
            .claim
            .as_ref()
            .map(|claim| claim.request.authority_fields());
        let current = if recorded.is_some() {
            self.request.authority_fields()
        } else {
            Vec::new()
        };
        cleanup_decision(recorded.as_deref(), &current, &self.members).map_err(
            |reason| match reason {
                CleanupRefusal::InvalidAuthority => {
                    Request::rejected("native cleanup authority is invalid")
                }
                CleanupRefusal::RepeatedName => {
                    Request::rejected("native cleanup repeats a member name")
                }
            },
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NativeClaimAuthority<'a> {
    pub generation: u64,
    pub home: &'a cma_runtime_wire::home_volume::HomeVolumePolicy,
    pub template_home: &'a cma_runtime_wire::home_volume::HomeVolumePolicy,
    pub digest: &'a str,
    pub service_account: &'a str,
    pub runtime_class: Option<&'a str>,
    pub pull_secrets: &'a [&'a str],
    pub provider_names: &'a [&'a str],
}

/// Rule — After the original spec, network and Home checks, accept only a positive generation, exact Home policy, canonical digest and valid provider labels.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    native_claim_authority_result(authority, valid),
))]
pub fn native_claim_authority_valid(authority: NativeClaimAuthority<'_>) -> bool {
    let home = authority.home;
    let template = authority.template_home;
    authority.generation > 0
        && home.mode as u8 == template.mode as u8
        && home.capacity_gib == template.capacity_gib
        && home.storage_class.as_str() == template.storage_class.as_str()
        && home.template_name.as_str() == template.template_name.as_str()
        && home.template_generation.as_str() == template.template_generation.as_str()
        && cma_runtime_wire::provider_finality::digest(authority.digest)
        && dns_label(authority.service_account)
        && match authority.runtime_class {
            Some(class) => dns_label(class),
            None => true,
        }
        && cma_runtime_wire::agent_sandbox::model::dns_label_list(authority.pull_secrets)
        && cma_runtime_wire::agent_sandbox::model::dns_label_list(authority.provider_names)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct NativePoolShape<'a> {
    pub cold_canary: bool,
    pub home: &'a cma_runtime_wire::home_volume::HomeVolumePolicy,
    pub image: &'a str,
    pub layout: Option<&'a str>,
    pub required_layout: &'a str,
    pub cpu_millis: u32,
    pub memory_mib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePoolShapeStep {
    ReadEncoding,
    ReadImagePin,
    Refused(&'static str),
    Accepted,
}

/// Rule — Require the recorded Home mode and image layout before encoding, then the original size bound and pinned image shape.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    native_pool_shape_result(shape, encoded, pin, result),
))]
pub fn native_pool_shape(
    shape: NativePoolShape<'_>,
    encoded: Option<Result<usize, ()>>,
    pin: Option<Option<(&str, &str)>>,
) -> NativePoolShapeStep {
    use cma_runtime_wire::home_volume::HomeVolumeMode;
    use NativePoolShapeStep::*;

    let full = matches!(shape.home.mode, HomeVolumeMode::NativeVctFullHomeV2);
    if shape.cold_canary && !full {
        return Refused("runtime canary pools require native full-home allocation");
    }
    if full
        && match shape.layout {
            Some(layout) => layout != shape.required_layout,
            None => true,
        }
    {
        return Refused("image does not support full /home initialization");
    }
    match encoded {
        None => return ReadEncoding,
        Some(Err(())) => return Refused("invalid native pool configuration"),
        Some(Ok(length)) if length > 64 * 1024 => {
            return Refused("native pool configuration exceeds its bound")
        }
        Some(Ok(_)) => (),
    }
    let Some(pin) = pin else {
        return ReadImagePin;
    };
    let Some((name, digest)) = pin else {
        return Refused("pool image must be pinned by digest");
    };
    if name.is_empty()
        || !cma_runtime_wire::provider_finality::digest(digest)
        || shape.image.as_bytes().len() > 2048
        || shape.image.chars().any(
            #[cfg_attr(verus_keep_ghost, verus_spec(whitespace: bool => ensures whitespace == scalar.is_whitespace()))]
            |scalar: char| scalar.is_whitespace(),
        )
        || shape.cpu_millis == 0 || shape.cpu_millis > 1_048_576
        || shape.memory_mib == 0 || shape.memory_mib > 1_048_576
        || !dns_label(&shape.home.storage_class)
        || (matches!(shape.home.mode, HomeVolumeMode::LegacySnapshot) && !dns_label(&shape.home.template_name))
    {
        Refused("invalid native warm pool configuration")
    } else {
        Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativePoolImage {
    ContractMismatch,
    BootstrapMismatch(&'static str),
    Accepted,
}

/// Rule — A recorded contract-three image keeps its legacy bootstrap label. Every other image requires the current contract and bootstrap labels in order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    native_pool_image_result(recorded, contract, bootstrap, current_contract, current_bootstrap, result),
))]
pub fn native_pool_image(
    recorded: bool,
    contract: Option<&str>,
    bootstrap: Option<&str>,
    current_contract: &str,
    current_bootstrap: &str,
) -> NativePoolImage {
    use NativePoolImage::*;
    if recorded && matches!(contract, Some(label) if label == "3") {
        if matches!(bootstrap, Some(label) if label == "1") {
            Accepted
        } else {
            BootstrapMismatch("recorded image does not support runtime pool assignment")
        }
    } else if !matches!(contract, Some(label) if label == current_contract) {
        ContractMismatch
    } else if !matches!(bootstrap, Some(label) if label == current_bootstrap) {
        BootstrapMismatch("image does not support runtime pool assignment")
    } else {
        Accepted
    }
}

// Rule — A missing Claim permits only an empty roster, and each recorded member has bounded DNS labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_members(claim, members@)))]
pub fn valid_cleanup_members<Request>(
    claim: Option<&Request>,
    members: &[NativePoolMember],
) -> bool {
    if (claim.is_none() && !members.is_empty()) || members.len() > 16 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            claim.is_some() || members.len() == 0,
            members.len() <= 16,
            index <= members.len(),
            cleanup_labels_prefix(members@, index as int),
        decreases members.len() - index
    ))]
    while index < members.len() {
        if !valid_cleanup_member(&members[index]) {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Each member has a DNS-valid name and UID, and the optional PVC identity follows the same grammar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_member_labels(member)))]
pub fn valid_cleanup_member(member: &NativePoolMember) -> bool {
    dns_label(member.name.as_str())
        && dns_label(member.uid.as_str())
        && match &member.pvc_uid {
            Some(uid) => dns_label(uid.as_str()),
            None => true,
        }
}

// Rule — No two roster entries refer to the same member name, regardless of either UID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == cleanup_names_distinct(members@)))]
pub fn unique_member_names(members: &[NativePoolMember]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= members.len(),
            cleanup_distinct_prefix(members@, index as int),
        decreases members.len() - index
    ))]
    while index < members.len() {
        let mut previous = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                previous <= index < members.len(),
                cleanup_distinct_prefix(members@, index as int),
                cleanup_name_new(members@, index as int, previous as int),
                previous < index && cleanup_name_new(members@, index as int, index as int)
                    ==> !cleanup_name_matches(members@, index as int, previous as int),
            decreases index - previous
        ))]
        while previous < index {
            if members[index].name.as_str() == members[previous].name.as_str() {
                return false;
            }
            previous += 1;
        }
        index += 1;
    }
    true
}
