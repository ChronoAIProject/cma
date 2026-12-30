//! Identity comparisons for a same-owner native Sandbox renewal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_renewal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RenewalReceiver<'a> {
    pub handle: &'a str,
    pub protocol: u32,
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
    pub member: &'a str,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RenewalPodIp {
    V4(u32),
    V6(u128),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RenewalPod<'a> {
    pub handle: &'a str,
    pub transport_epoch: u64,
    pub transport_sandbox_id: Option<&'a str>,
    pub request_digest: Option<&'a str>,
    pub sandbox_name: &'a str,
    pub sandbox_uid: &'a str,
    pub pod_name: &'a str,
    pub pod_uid: &'a str,
    pub ip: RenewalPodIp,
    pub generation: Option<u64>,
    pub container_id: Option<&'a str>,
    pub restart_count: Option<i32>,
}

/// Match all receiver and runtime identity fields. A confirmation supplies
/// the nonce from the consumed challenge. Other exchanges supply no nonce.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    renewal_exchange_result(expected, observed, issued_nonce, nonce, result)
))]
pub fn matches_renewal_exchange(
    expected: RenewalReceiver<'_>,
    observed: RenewalReceiver<'_>,
    issued_nonce: Option<&str>,
    nonce: Option<&str>,
) -> bool {
    expected.handle == observed.handle
        && expected.protocol == observed.protocol
        && expected.sandbox_id == observed.sandbox_id
        && expected.generation == observed.generation
        && expected.boot_id == observed.boot_id
        && expected.home_identity == observed.home_identity
        && expected.member == observed.member
        && expected.epoch == observed.epoch
        && same_text(issued_nonce, nonce)
}

/// Match the full qualified incarnation for both readback and cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    renewal_pod_result(expected, observed, result)
))]
pub fn matches_renewal_pod(expected: RenewalPod<'_>, observed: RenewalPod<'_>) -> bool {
    let same_ip = match (expected.ip, observed.ip) {
        (RenewalPodIp::V4(a), RenewalPodIp::V4(b)) => a == b,
        (RenewalPodIp::V6(a), RenewalPodIp::V6(b)) => a == b,
        _ => false,
    };
    expected.handle == observed.handle
        && expected.transport_epoch == observed.transport_epoch
        && same_text(expected.transport_sandbox_id, observed.transport_sandbox_id)
        && same_text(expected.request_digest, observed.request_digest)
        && expected.sandbox_name == observed.sandbox_name
        && expected.sandbox_uid == observed.sandbox_uid
        && expected.pod_name == observed.pod_name
        && expected.pod_uid == observed.pod_uid
        && same_ip
        && expected.generation == observed.generation
        && same_text(expected.container_id, observed.container_id)
        && expected.restart_count == observed.restart_count
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == (renewal_optional_text(a) == renewal_optional_text(b))
))]
fn same_text(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}
