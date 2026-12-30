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

/// Rule — Match every receiver field and require the issued nonce to equal the supplied nonce.
/// A confirmation supplies the nonce from the consumed challenge. Other exchanges supply no nonce.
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
        && issued_nonce == nonce
}

/// Rule — Only the exact native incarnation matches for fresh binding checks and cancellation.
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
        && expected.transport_sandbox_id == observed.transport_sandbox_id
        && expected.request_digest == observed.request_digest
        && expected.sandbox_name == observed.sandbox_name
        && expected.sandbox_uid == observed.sandbox_uid
        && expected.pod_name == observed.pod_name
        && expected.pod_uid == observed.pod_uid
        && same_ip
        && expected.generation == observed.generation
        && expected.container_id == observed.container_id
        && expected.restart_count == observed.restart_count
}

/// Each phase follows completed evidence for the same prepared Revive attempt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviveReceiverStage {
    Prepared,
    Challenged,
    ConfirmQualified,
    Acknowledged,
    Qualified,
    Sending,
}

/// Rule — Preserve the order of the challenge, exact ACK, joined proofs and Reopen.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == revive_receiver_order(current, next)
))]
pub fn advances_revive_receiver(current: ReviveReceiverStage, next: ReviveReceiverStage) -> bool {
    use ReviveReceiverStage::*;
    matches!(
        (current, next),
        (Prepared, Challenged)
            | (Challenged, ConfirmQualified)
            | (ConfirmQualified, Acknowledged)
            | (Acknowledged, Qualified)
            | (Qualified, Sending)
    )
}

/// Rule — Only a positive remaining lease and current placement can authorize a prepared send.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == revive_send_authority(remaining_ns, placed)
))]
pub fn authorizes_prepared_revive_send(remaining_ns: u128, placed: bool) -> bool {
    remaining_ns > 0 && placed
}

/// Rule — A prepared Reopen must send on its first unconstrained poll.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == revive_poll_rule(stage, pending)
))]
pub fn prepared_revive_poll_allowed(stage: ReviveReceiverStage, pending: bool) -> bool {
    !pending || matches!(stage, ReviveReceiverStage::Sending)
}

/// Rule — The admitted Sandbox and generation must match the two distinct physical checkouts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == revive_preparation_rule(sandbox, generation, bound_sandbox, bound_generation, slots)
))]
pub fn matches_prepared_revive_streams(
    sandbox: &str,
    generation: u64,
    bound_sandbox: Option<&str>,
    bound_generation: Option<u64>,
    slots: Option<(u64, u64)>,
) -> bool {
    let distinct = match slots {
        Some((ownership, control)) => ownership != control,
        None => true,
    };
    bound_sandbox == Some(sandbox) && bound_generation == Some(generation) && distinct
}

/// Rule — A reusable HTTP binding has a known running incarnation and, outside Ownership, the bound Sandbox and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == reusable_native_binding_rule(ownership, has_sandbox, has_digest, container_id_len, restart_count)
))]
pub fn reusable_native_binding(
    ownership: bool,
    has_sandbox: bool,
    has_digest: bool,
    container_id_len: Option<usize>,
    restart_count: Option<i32>,
) -> bool {
    let known_container = match container_id_len {
        Some(length) => length > 0,
        None => false,
    };
    let known_restart = match restart_count {
        Some(count) => count >= 0,
        None => false,
    };
    (ownership || (has_sandbox && has_digest)) && known_container && known_restart
}
