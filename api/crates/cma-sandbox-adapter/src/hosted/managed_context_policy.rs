//! Check the original managed context ownership and exact runtime receipts.
use cma_runtime_wire::wire::WireOperation;
use cma_sandbox_contract::error::AdapterError;
use super::exchange_policy::exchange_reply_matches;
use cma_sandbox_contract::ingress_budget::{
    admitted_error::AdmittedError, AdmissionRefusal,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("managed_context_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ContextSourceOwner {
    pub source: bool,
    pub binding: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures context_source_owner_rule(observed, owned)))]
pub fn context_source_owned(observed: Option<ContextSourceOwner>) -> bool {
    match observed {
        None => true,
        Some(owner) => owner.source && matches!(owner.binding, Some(true)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(owned => ensures context_binding_owner_rule(root, backend, access, provider, owned)))]
pub fn context_binding_owned(root: bool, backend: Option<bool>,
    access: Option<ContextSourceOwner>, provider: Option<ContextSourceOwner>) -> bool {
    root && matches!(backend, Some(true))
        && context_source_owned(access)
        && context_source_owned(provider)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures managed_status_ready_rule(identity, filesystem, credential, restoring, ready)))]
pub fn managed_status_ready(identity: bool, filesystem: bool, credential: bool, restoring: bool) -> bool {
    identity && filesystem && credential && !restoring
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures managed_receipt_gate_rule(sequence, matches, exact)))]
pub fn managed_receipt_gate(sequence: u64, matches: Option<bool>) -> bool {
    sequence != 0 && matches == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures managed_receipt_identity_rule(sequence, observed, supplied, exact)))]
pub fn managed_receipt_identity(sequence: u64, observed: Option<&str>, supplied: &str) -> bool {
    let equal = match observed {
        Some(actual) => Some(actual == supplied),
        None => None,
    };
    managed_receipt_gate(sequence, equal)
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures managed_instruction_write_rule(path, digest, bytes, exact)))]
pub fn managed_instruction_write_matches(path: bool, digest: Option<bool>, bytes: Option<bool>) -> bool {
    path && digest == Some(true) && bytes == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures managed_guidance_bytes_rule(bytes@, allowed)))]
pub fn managed_guidance_allowed(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > 16 * 1024 {
        return false;
    }
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes@.len(),
            0 < bytes@.len() <= 16 * 1024,
            forall |i: int| 0 <= i < index ==> bytes@[i] != 0,
        decreases bytes@.len() - index,
    ))]
    while index < bytes.len() {
        if bytes[index] == 0 {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < bytes@.len() && bytes@[i] == 0);
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures managed_guidance_history_rule(count, rows@, allowed)))]
pub fn managed_guidance_history_allowed(count: usize, rows: &[&[u8]]) -> bool {
    if count > 8 || count != rows.len() {
        return false;
    }
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len() == count <= 8,
            forall |i: int| 0 <= i < index ==> guidance_bytes_allowed(#[trigger] rows@[i]@),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if !managed_guidance_allowed(rows[index]) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < rows@.len() && !guidance_bytes_allowed(#[trigger] rows@[i]@));
            }
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_guidance_size_rule(guidance, owner, result)))]
pub fn managed_guidance_size(guidance: usize, owner: usize) -> Option<usize> {
    let separator = if owner == 0 { 0 } else { 2 };
    let Some(combined) = guidance.checked_add(owner) else { return None; };
    let Some(total) = combined.checked_add(separator) else { return None; };
    if total <= 32 * 1024 { Some(total) } else { None }
}

#[cfg_attr(verus_keep_ghost, verus_spec(offset => ensures managed_prefix_offset_rule(original@, prefix@, offset)))]
pub fn managed_prefix_offset(original: &[u8], prefix: &[u8]) -> Option<usize> {
    if prefix.len() > original.len() {
        return None;
    }
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= prefix@.len() <= original@.len(),
            forall |i: int| 0 <= i < index ==> prefix@[i] == original@[i],
        decreases prefix@.len() - index,
    ))]
    while index < prefix.len() {
        if original[index] != prefix[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < prefix@.len() && prefix@[i] != original@[i]);
            }
            return None;
        }
        index += 1;
    }
    if original.len() == prefix.len() {
        return Some(prefix.len());
    }
    if original.len() - prefix.len() >= 2
        && original[prefix.len()] == b'\n'
        && original[prefix.len() + 1] == b'\n'
    {
        Some(prefix.len() + 2)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(best => ensures managed_prefix_selection_rule(rows@, best)))]
pub fn managed_prefix_selection(rows: &[Option<usize>]) -> Option<usize> {
    let mut best = None;
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(),
            managed_prefix_selection_rule(rows@.take(index as int), best),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if let Some(bytes) = rows[index] {
            if match best {
                None => true,
                Some(old) => match rows[old] {
                    Some(previous) => bytes >= previous,
                    None => false,
                },
            } {
                best = Some(index);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(index == rows@.len());
        assert(rows@.take(index as int) =~= rows@);
    }
    best
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures managed_goal_receipt_rule(fields, version, reported, expected, absent, exact)))]
pub fn managed_goal_receipt_matches(fields: Option<usize>, version: bool, reported: Option<&str>, expected: &str, absent: bool) -> bool {
    fields == Some(3) && version && matches!(reported, Some(session) if session == expected) && absent
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures managed_goal_stable_rule(receipt, status, accepted)))]
pub fn managed_goal_stable(receipt: bool, status: Option<bool>) -> bool {
    receipt && status == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextToolAuthority {
    Access,
    Provider,
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures context_tool_authority_rule(access, provider, installed, selected)))]
pub fn context_tool_authority(access: bool, provider: bool, installed: Option<ContextToolAuthority>) -> Option<ContextToolAuthority> {
    use ContextToolAuthority::*;
    match (access, provider, installed) {
        (true, false, None | Some(Access)) => Some(Access),
        (false, true, None | Some(Provider)) => Some(Provider),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures managed_unique_tool_rule(rows@, selected)))]
pub fn managed_unique_tool(rows: &[bool]) -> Option<usize> {
    let mut found: Option<usize> = None;
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(),
            match found {
                None => forall |i: int| 0 <= i < index ==> !rows@[i],
                Some(selected) => selected < index && rows@[selected as int]
                    && forall |i: int| 0 <= i < index && i != selected ==> !rows@[i],
            },
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if rows[index] {
            if let Some(_previous) = found {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(_previous < index && rows@[_previous as int] && rows@[index as int]);
                    assert(exists |i: int, j: int| 0 <= i < j < rows@.len() && rows@[i] && rows@[j]);
                }
                return None;
            }
            found = Some(index);
        }
        index += 1;
    }
    found
}

/// Rule — Only strict goal inspection reserves copies of the original Sandbox and Home identities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_goal_identity_bytes_rule(strict, sandbox, home, result)))]
pub fn managed_goal_identity_bytes(strict: bool, sandbox: usize, home: usize) -> Option<usize> {
    if strict {
        sandbox.checked_add(home)
    } else {
        Some(0)
    }
}

/// Rule — A malformed decoded source in strict mode keeps the original unsupported refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures managed_goal_decode_error_rule(strict, error, result)))]
pub fn managed_goal_decode_error<E>(strict: bool, error: AdmittedError<E>) -> AdmittedError<E> {
    if strict && matches!(
        error.refusal(),
        Some(AdmissionRefusal::InvalidPlan { phase }) if phase == "admitted source JSON"
    ) {
        AdmittedError::Unsupported("retained native goal state does not permit transport refresh")
    } else {
        error
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InstructionReplyObservation {
    Failure(WireOperation),
    Frame(Option<WireOperation>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionReplyRoute {
    Failure,
    Unexpected,
    Continue,
}

/// Rule — Only a matching failure tag authorizes rendering its original failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures instruction_reply_route_rule(expected, observed, result)))]
pub fn instruction_reply_route(
    expected: WireOperation,
    observed: InstructionReplyObservation,
) -> InstructionReplyRoute {
    match observed {
        InstructionReplyObservation::Failure(operation) => {
            if exchange_reply_matches(expected, Some(operation)) {
                InstructionReplyRoute::Failure
            } else {
                InstructionReplyRoute::Unexpected
            }
        }
        InstructionReplyObservation::Frame(operation) => {
            if exchange_reply_matches(expected, operation) {
                InstructionReplyRoute::Continue
            } else {
                InstructionReplyRoute::Unexpected
            }
        }
    }
}

/// Rule — Reserve three decoded bytes for each complete or partial quartet.
/// Source: base64 0.22.1, decode.rs::decoded_len_estimate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures instruction_decode_capacity_rule(encoded, result)))]
pub fn instruction_decode_capacity(encoded: usize) -> usize {
    let groups = encoded / 4 + if encoded % 4 == 0 { 0 } else { 1 };
    groups * 3
}

/// Rule — Prefer the supplied tool transport, otherwise keep the installed binding.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures context_transport_selection_rule(explicit, installed, selected)))]
pub fn context_transport_selection<T>(explicit: Option<T>, installed: Option<T>) -> Option<T> {
    match explicit {
        Some(value) => Some(value),
        None => installed,
    }
}

/// Rule — Only a provider rejection becomes the fixed maintenance refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures context_tool_refusal_rule(observed, refusal)))]
pub fn context_tool_refusal(observed: Option<&AdapterError>) -> Option<&'static str> {
    match observed {
        Some(AdapterError::Rejected(_)) => Some("retained tool transport authority refused maintenance"),
        _ => None,
    }
}
