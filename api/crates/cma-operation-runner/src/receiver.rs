//! Compare receiver claims before an operation context is renewed.

use cma_sandbox_domain::lease::{ActiveOpLease, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverResource<'a> {
    Sandbox,
    Workspace(&'a str),
    Agent(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ReceiverQuiescence<'a> {
    Allocation {
        id: &'a str,
        claim: Option<(&'a str, &'a str)>,
        controller: Option<(&'a str, &'a str)>,
    },
    AgentSlot {
        runtime: &'a str,
        boot: &'a str,
        slot: &'a str,
        fence: u64,
    },
    RetainedRuntime(ReceiverIdentity<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverIdentity<'a> {
    pub runtime: &'a str,
    pub boot: &'a str,
    pub home: &'a str,
}

/// The retained context fields used before reading current receiver custody.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverClaim<'a> {
    pub sandbox: &'a str,
    pub resource: ReceiverResource<'a>,
    pub target: ReceiverQuiescence<'a>,
    pub lease: &'a ActiveOpLease,
    pub epoch: u64,
    pub generation: u64,
    pub attempt: u32,
}

/// Rule — Compare the optional provider object UID and resource version together.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_object_frame_result(left, right, result)))]
pub fn provider_object_frame_matches(
    left: Option<(&str, &str)>,
    right: Option<(&str, &str)>,
) -> bool {
    match (left, right) {
        (Some((left_uid, left_version)), Some((right_uid, right_version))) => {
            left_uid == right_uid && left_version == right_version
        }
        (None, None) => true,
        _ => false,
    }
}

/// Rule — Pin the resource and its complete quiescence target independently of epoch and numbered lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_claim_context_result(left, right, result)))]
pub fn receiver_claim_context_matches(left: ReceiverClaim<'_>, right: ReceiverClaim<'_>) -> bool {
    left.sandbox == right.sandbox
        && left.generation == right.generation
        && left.attempt == right.attempt
        && match (left.resource, right.resource) {
            (ReceiverResource::Sandbox, ReceiverResource::Sandbox) => true,
            (ReceiverResource::Workspace(left), ReceiverResource::Workspace(right))
            | (ReceiverResource::Agent(left), ReceiverResource::Agent(right)) => left == right,
            _ => false,
        }
        && match (left.target, right.target) {
            (
                ReceiverQuiescence::Allocation {
                    id: left,
                    claim: left_claim,
                    controller: left_controller,
                },
                ReceiverQuiescence::Allocation {
                    id: right,
                    claim: right_claim,
                    controller: right_controller,
                },
            ) => {
                left == right
                    && provider_object_frame_matches(left_claim, right_claim)
                    && provider_object_frame_matches(left_controller, right_controller)
            }
            (
                ReceiverQuiescence::AgentSlot {
                    runtime: left,
                    boot: left_boot,
                    slot: left_slot,
                    fence: left_fence,
                },
                ReceiverQuiescence::AgentSlot {
                    runtime: right,
                    boot: right_boot,
                    slot: right_slot,
                    fence: right_fence,
                },
            ) => {
                left == right
                    && left_boot == right_boot
                    && left_slot == right_slot
                    && left_fence == right_fence
            }
            (
                ReceiverQuiescence::RetainedRuntime(left),
                ReceiverQuiescence::RetainedRuntime(right),
            ) => {
                left.runtime == right.runtime && left.boot == right.boot && left.home == right.home
            }
            _ => false,
        }
}

/// Rule — Preserve the complete claim frame and epoch while allowing only a lease extension.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revive_operation_renewal_result(observed, expected, result)))]
pub fn receiver_operation_renews(observed: ReceiverClaim<'_>, expected: ReceiverClaim<'_>) -> bool {
    receiver_claim_context_matches(observed, expected)
        && observed.epoch == expected.epoch
        && observed.lease.renews(expected.lease)
}

/// Rule — The lease bounds both phases. The operation budget also bounds execution. Equality with server time has expired.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_operation_expiry_result(phase, lease_until_ms, deadline_at_ms, server_now_ms, result)))]
pub fn receiver_operation_expiry(
    phase: OpExecPhase,
    lease_until_ms: i64,
    deadline_at_ms: i64,
    server_now_ms: i64,
) -> Option<i64> {
    let expiry = if matches!(phase, OpExecPhase::Executing) && deadline_at_ms < lease_until_ms {
        deadline_at_ms
    } else {
        lease_until_ms
    };
    if server_now_ms < expiry {
        Some(expiry)
    } else {
        None
    }
}
