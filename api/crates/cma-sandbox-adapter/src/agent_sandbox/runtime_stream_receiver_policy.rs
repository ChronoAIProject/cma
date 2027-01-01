//! Authority checks for captured native receiver evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_stream_receiver_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverTransition {
    Replacement,
    Pause,
    Retirement,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_transition_generation_rule(transition, captured, requested, result)))]
pub fn receiver_transition_generation(
    transition: ReceiverTransition,
    captured: Option<u64>,
    requested: u64,
) -> bool {
    match captured {
        Some(captured) if captured != 0 => match transition {
            ReceiverTransition::Replacement => captured < requested,
            ReceiverTransition::Pause => captured <= requested,
            ReceiverTransition::Retirement => captured == requested,
        },
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_captured_identity_rule(name, uid, captured_name, captured_uid, captured_pod_uid, result)))]
pub fn receiver_captured_identity(
    name: &str,
    uid: &str,
    captured_name: &str,
    captured_uid: &str,
    captured_pod_uid: &str,
) -> bool {
    name == captured_name && uid == captured_uid && !captured_pod_uid.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_member_observation_rule(transition, actual_name, expected_name, deleting, ready, operating_mode, sandbox, expected_sandbox, generation, expected_generation, result)))]
pub fn receiver_member_observation(
    transition: ReceiverTransition,
    actual_name: &str,
    expected_name: &str,
    deleting: bool,
    ready: bool,
    operating_mode: Option<&str>,
    sandbox: Option<&str>,
    expected_sandbox: &str,
    generation: Option<&str>,
    expected_generation: &str,
) -> bool {
    actual_name == expected_name
        && sandbox == Some(expected_sandbox)
        && match transition {
            ReceiverTransition::Replacement => {
                !deleting && ready && operating_mode == Some("Running")
                    && generation == Some(expected_generation)
            }
            ReceiverTransition::Pause => {
                !deleting && operating_mode == Some("Suspended")
                    && generation == Some(expected_generation)
            }
            ReceiverTransition::Retirement => deleting,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_needs_second_absence_rule(member_name, captured_name, result)))]
pub fn receiver_needs_second_absence(member_name: &str, captured_name: &str) -> bool {
    member_name != captured_name
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_receiver_identity_rule(name, uid, captured_name, captured_uid, pod_uid, generation, captured_generation, result)))]
pub fn retired_receiver_identity(
    name: &str,
    uid: &str,
    captured_name: &str,
    captured_uid: &str,
    pod_uid: &str,
    generation: u64,
    captured_generation: Option<u64>,
) -> bool {
    receiver_captured_identity(name, uid, captured_name, captured_uid, pod_uid)
        && receiver_transition_generation(ReceiverTransition::Retirement, captured_generation, generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_member_state_rule(actual_name, name, deleting, sandbox, expected_sandbox, result)))]
pub fn retired_member_state(
    actual_name: &str,
    name: &str,
    deleting: bool,
    sandbox: Option<&str>,
    expected_sandbox: &str,
) -> bool {
    actual_name == name && deleting && sandbox == Some(expected_sandbox)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_pod_absence_rule(name, captured_name, first, second, result)))]
pub fn retired_pod_absence(
    name: &str,
    captured_name: &str,
    first: Option<&str>,
    second: Option<&str>,
) -> bool {
    first.is_some() && (name == captured_name || second.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_second_read_rule(name, captured_name, first, result)))]
pub fn retired_second_read_needed(name: &str, captured_name: &str, first: Option<&str>) -> bool {
    first.is_some() && receiver_needs_second_absence(name, captured_name)
}
