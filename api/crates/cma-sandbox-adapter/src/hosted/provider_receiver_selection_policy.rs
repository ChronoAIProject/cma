//! Match the captured receiver and every provider observation before ownership exchange.
use crate::hosted_acp_declaration::{ready_owners_match, ReadyOwner};
use crate::receiver_renewal::{matches_renewal_pod, RenewalPod, RenewalPodIp};

#[cfg(verus_keep_ghost)]
use crate::hosted_acp_declaration::ready_owners_rule;
#[cfg(verus_keep_ghost)]
use crate::receiver_renewal::{renewal_optional_text, renewal_pod_rule};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_receiver_selection_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementIdentity<'a> {
    pub uid: &'a str,
    pub container: Option<&'a str>,
    pub restart: Option<i32>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetirementTarget<'a> {
    pub handle: &'a str,
    pub identity: RetirementIdentity<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeIdentity<'a> {
    pub epoch: u64,
    pub sandbox: Option<&'a str>,
    pub request_digest: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverSnapshot<'a> {
    pub retirement: Option<RetirementTarget<'a>>,
    pub identity: Option<NativeIdentity<'a>>,
    pub binding: Option<RenewalPod<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures retirement_identity_rule(observed, expected, exact)))]
pub fn retirement_identity_matches(
    observed: RetirementIdentity<'_>,
    expected: RetirementIdentity<'_>,
) -> bool {
    observed.uid == expected.uid
        && observed.container == expected.container
        && observed.restart == expected.restart
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures native_identity_rule(observed, expected, exact)))]
pub fn native_identity_matches(observed: NativeIdentity<'_>, expected: NativeIdentity<'_>) -> bool {
    observed.epoch == expected.epoch
        && observed.sandbox == expected.sandbox
        && observed.request_digest == expected.request_digest
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures selected_receiver_identity_rule(observed, expected, address, host, exact)))]
pub fn selected_receiver_matches(
    observed: Option<RetirementIdentity<'_>>,
    expected: RetirementIdentity<'_>,
    address: RenewalPodIp,
    host: Option<RenewalPodIp>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    retirement_identity_matches(observed, expected)
        && match (address, host) {
            (RenewalPodIp::V4(address), Some(RenewalPodIp::V4(host))) => address == host,
            (RenewalPodIp::V6(address), Some(RenewalPodIp::V6(host))) => address == host,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures receiver_snapshot_rule(original, fresh, exact)))]
pub fn receiver_snapshot_matches(
    original: ReceiverSnapshot<'_>,
    fresh: ReceiverSnapshot<'_>,
) -> bool {
    let same_retirement = match (original.retirement, fresh.retirement) {
        (Some(left), Some(right)) => {
            left.handle == right.handle
                && retirement_identity_matches(left.identity, right.identity)
        }
        (None, None) => true,
        _ => false,
    };
    same_retirement
        && match (original.identity, fresh.identity) {
            (Some(left), Some(right)) => native_identity_matches(left, right),
            (None, None) => true,
            _ => false,
        }
        && match (original.binding, fresh.binding) {
            (Some(left), Some(right)) => matches_renewal_pod(left, right),
            (None, None) => true,
            _ => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures retry_receiver_rule(original, fresh, exact)))]
pub fn retry_receiver_matches(original: ReceiverSnapshot<'_>, fresh: ReceiverSnapshot<'_>) -> bool {
    original.retirement.is_some() && receiver_snapshot_matches(original, fresh)
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures retry_control_rule(original, fresh, original_token, fresh_token, exact)))]
pub fn retry_control_matches(
    original: &str,
    fresh: Option<&str>,
    original_token: Option<&str>,
    fresh_token: Option<&str>,
) -> bool {
    matches!(fresh, Some(url) if url == original) && original_token == fresh_token
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AcknowledgementRefusal {
    ProtocolMismatch,
    AuthorityLost,
}

#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures owner_acknowledgement_rule(protocol, required, echoed, retained, refusal)))]
pub fn owner_acknowledgement_refusal(
    protocol: u32,
    required: u32,
    echoed: ReadyOwner<'_>,
    retained: ReadyOwner<'_>,
) -> Option<AcknowledgementRefusal> {
    if protocol != required {
        Some(AcknowledgementRefusal::ProtocolMismatch)
    } else if !ready_owners_match(echoed, retained) {
        Some(AcknowledgementRefusal::AuthorityLost)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures current_receiver_owner_rule(current, retained, exact)))]
pub fn current_receiver_owner_matches(
    current: Option<ReadyOwner<'_>>,
    retained: ReadyOwner<'_>,
) -> bool {
    match current {
        Some(current) => ready_owners_match(current, retained),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures receiver_lease_owner_rule(current, retained, requested, exact)))]
pub fn receiver_lease_owner_matches(
    current: ReadyOwner<'_>,
    retained: ReadyOwner<'_>,
    requested: &str,
) -> bool {
    let agent_matches = retained.agent_id == requested;
    ready_owners_match(current, retained) && agent_matches
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct NativeLeaseObservation<'a> {
    pub sandbox: Option<&'a str>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_lease_identity_rule(observation, result)))]
pub fn native_lease_identity(
    observation: Option<NativeLeaseObservation<'_>>,
) -> Result<Option<(&str, u64)>, ()> {
    match observation {
        None => Ok(None),
        Some(NativeLeaseObservation {
            sandbox: Some(id),
            generation: Some(generation),
        }) if !id.is_empty() && generation > 0 => Ok(Some((id, generation))),
        Some(_) => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures held_receiver_cache_gate_rule(prerequisite, observed, admitted)))]
pub fn held_receiver_cache_admitted(prerequisite: bool, observed: Option<bool>) -> bool {
    prerequisite && matches!(observed, Some(true))
}
