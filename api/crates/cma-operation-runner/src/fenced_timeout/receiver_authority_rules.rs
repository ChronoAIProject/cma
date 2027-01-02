//! Decisions for the running Sandbox operation's receiver and placement.

use super::sandbox_dispatch_rules::{dispatch_context_identity, AuthorityDecision};
use super::{OperationContext, QuiescenceTarget};
use crate::receiver::{
    receiver_scope_identity_matches, worker_receiver_authorizes, worker_receiver_token,
    worker_unbound_create_authorizes, ReceiverIdentity, RetainedReceiver, TakeoverTarget,
    WorkerReceiverAuthority,
};
pub use cma_runtime_wire::owner_protocol::SandboxOwnerToken;
use cma_sandbox_domain::lease::MajorOpKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_authority_rules_spec.rs");

/// Which observed receiver may authorize this admitted Sandbox operation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum SandboxAuthorityObservation<'a> {
    Receiver(WorkerReceiverAuthority<'a>),
    UndispatchedCreate,
}

/// Rule — Validate the full receiver owner before sampling its clock; a live Pause additionally matches the exact retained runtime. Undispatched cold Create must be unbound before sampling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_authority_result(claim, observed, remaining_ns, result)))]
pub fn sandbox_authority(
    claim: &OperationContext,
    observed: SandboxAuthorityObservation<'_>,
    remaining_ns: Option<u128>,
) -> AuthorityDecision {
    match observed {
        SandboxAuthorityObservation::Receiver(observed) => {
            let lease = claim.lease.observe();
            let Some(token) = worker_receiver_token(
                lease.owner,
                claim.owner_epoch,
                claim.sandbox_id.as_str(),
                observed,
            ) else {
                return AuthorityDecision::Refuse;
            };
            let Some(remaining) = remaining_ns else {
                return AuthorityDecision::Observe;
            };
            let retained = match &claim.quiescence_target {
                QuiescenceTarget::RetainedRuntime {
                    runtime_id,
                    boot_id,
                    home_identity,
                } => Some(RetainedReceiver {
                    generation: claim.runtime_generation,
                    identity: ReceiverIdentity {
                        runtime: runtime_id.as_str(),
                        boot: boot_id.as_str(),
                        home: home_identity.as_str(),
                    },
                }),
                _ => None,
            };
            if worker_receiver_authorizes(lease.kind, retained, token, remaining) {
                AuthorityDecision::Authorize
            } else {
                AuthorityDecision::Refuse
            }
        }
        SandboxAuthorityObservation::UndispatchedCreate => {
            let kind = claim.lease.observe().kind;
            if !matches!(kind, MajorOpKind::ProvisionSandbox)
                || !matches!(
                    &claim.quiescence_target,
                    QuiescenceTarget::Allocation {
                        claim: None,
                        controller: None,
                        ..
                    }
                )
            {
                return AuthorityDecision::Refuse;
            }
            let Some(remaining) = remaining_ns else {
                return AuthorityDecision::Observe;
            };
            if worker_unbound_create_authorizes(
                kind,
                TakeoverTarget::Allocation {
                    claim_present: false,
                    controller_present: false,
                },
                remaining,
            ) {
                AuthorityDecision::Authorize
            } else {
                AuthorityDecision::Refuse
            }
        }
    }
}

/// Rule — Check the exact scoped claim, with only expiry allowed to change, before checking current placement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_claim_result(expected, observed, placement, result)))]
pub fn scope_claim(
    expected: &OperationContext,
    observed: &OperationContext,
    placement: Option<bool>,
) -> AuthorityDecision {
    if !dispatch_context_identity(observed, expected) {
        return AuthorityDecision::Refuse;
    }
    match placement {
        None => AuthorityDecision::Observe,
        Some(true) => AuthorityDecision::Authorize,
        Some(false) => AuthorityDecision::Refuse,
    }
}

/// Rule — A scoped store read requires current placement and the candidate's exact Sandbox and member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_read_identity_result(placed, claim, candidate, member, result)))]
pub fn scope_read_identity(
    placed: bool,
    claim: &OperationContext,
    candidate: &str,
    member: &str,
) -> bool {
    placed
        && receiver_scope_identity_matches(
            candidate,
            member,
            claim.sandbox_id.as_str(),
            claim.lease.observe().owner,
        )
}

/// Rule — The store must return the same renewed operation before placement is checked again; preserve the full observed context.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_renewed_read_result(expected, observed, placement, result)))]
pub fn scope_renewed_read(
    expected: &OperationContext,
    observed: &OperationContext,
    placement: Option<bool>,
) -> AuthorityDecision {
    if !observed.renews_receiver_operation(expected) {
        return AuthorityDecision::Refuse;
    }
    match placement {
        None => AuthorityDecision::Observe,
        Some(true) => AuthorityDecision::Authorize,
        Some(false) => AuthorityDecision::Refuse,
    }
}

/// Rule — A different committed epoch requires an exact bound receiver read; a matching epoch skips it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_binding_result(expected_epoch, committed_epoch, binding, result)))]
pub fn scope_binding(
    expected_epoch: u64,
    committed_epoch: u64,
    binding: Option<bool>,
) -> AuthorityDecision {
    if expected_epoch == committed_epoch {
        return AuthorityDecision::Authorize;
    }
    match binding {
        None => AuthorityDecision::Observe,
        Some(true) => AuthorityDecision::Authorize,
        Some(false) => AuthorityDecision::Refuse,
    }
}

/// The handle and complete wire identity of a candidate receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReceiverBinding<'a> {
    pub handle: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home: &'a str,
}

/// Rule — A receiver must be the requested exact handle and complete runtime identity before final placement is read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_receiver_binding_result(expected, observed, placement, result)))]
pub fn scope_receiver_binding(
    expected: ReceiverBinding<'_>,
    observed: ReceiverBinding<'_>,
    placement: Option<bool>,
) -> AuthorityDecision {
    if expected.handle != observed.handle
        || expected.sandbox != observed.sandbox
        || expected.generation != observed.generation
        || expected.boot != observed.boot
        || expected.home != observed.home
    {
        return AuthorityDecision::Refuse;
    }
    match placement {
        None => AuthorityDecision::Observe,
        Some(true) => AuthorityDecision::Authorize,
        Some(false) => AuthorityDecision::Refuse,
    }
}

/// Rule — The running effect must enter before the sampled monotonic boundary, and an eligible entry retains its exact optional trace witness.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_entry_result(remaining_ns, witness, result)))]
pub fn scope_entry<'a>(remaining_ns: u128, witness: Option<&'a str>) -> Option<Option<&'a str>> {
    if remaining_ns == 0 {
        None
    } else {
        Some(witness)
    }
}

/// Rule — A placement can keep an existing claim across revisions only on the exact member and canonical assigned shard.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_assigns_shard_result(scope, member, shard, canonical, result)))]
pub fn scope_assigns_shard(
    scope: &cma_sandbox_domain::placement::WorkScope<'_>,
    member: &str,
    shard: u16,
    canonical: u16,
) -> bool {
    scope.member_instance_id == member
        && scope.accepts_placement(scope.placement_revision, shard, canonical)
}

/// The placement wait may end before the inner future or return its exact optional output.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ScopeCompletion<T> {
    PlacementEnded,
    Complete(Option<T>),
}

/// Rule — Only an absent outer placement result records lost placement; a completed inner effect retains its exact output, including absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_completion_result(observed, result)))]
pub fn scope_completion<T>(observed: Option<Option<T>>) -> ScopeCompletion<T> {
    match observed {
        Some(output) => ScopeCompletion::Complete(output),
        None => ScopeCompletion::PlacementEnded,
    }
}
