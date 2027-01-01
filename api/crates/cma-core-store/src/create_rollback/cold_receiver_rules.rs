//! Decide which stored Create row may receive the native credential.

use super::home_dispatch_rules::{home_marker_is_sent, HomeMarker};
use crate::retained_provider_readback::revive_dispatch_rules::lower_hex_32;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cold_receiver_rules_spec.rs");

/// Whether a Create row names a qualified receiver.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiverVerdict {
    Qualified,
    Absent,
    /// The detached authority on the row disagrees with its allocation.
    Contradicted,
}

/// Rule — Only a cold Create has this receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(cold => ensures cold_create_rule(kind, cold)))]
pub fn has_cold_receiver(kind: MajorOpKind) -> bool {
    match kind {
        MajorOpKind::ProvisionSandbox => true,
        _ => false,
    }
}

/// Rule — A row without one of the two exact allocation markers is no receiver. It is a contradiction when it holds a detached authority.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict =>
    requires observed matches Some(stored) ==>
        crate::rules::answers_one_result_for(same, stored, plain) && crate::rules::answers_one_result_for(same, stored, journaled),
    ensures receiver_marker_rule(detached, observed, plain, journaled, same, verdict)
))]
pub fn receiver_marker<D: Copy>(
    detached: bool,
    observed: Option<D>,
    plain: D,
    journaled: D,
    same: impl Fn(D, D) -> bool,
) -> ReceiverVerdict {
    let Some(observed) = observed else {
        return unqualified(detached);
    };
    if same(observed, plain) || same(observed, journaled) {
        ReceiverVerdict::Qualified
    } else {
        unqualified(detached)
    }
}

/// Rule — An executing Create reads its parent. A Create in rollback also proves its Home request.
#[cfg_attr(verus_keep_ghost, verus_spec(parent =>
    requires
        phase is Executing ==> crate::rules::answers_one_result(read),
        phase is FencingRollback ==> crate::rules::answers_one_result(read_rollback),
    ensures receiver_parent_rule(phase, read, read_rollback, parent)
))]
pub fn receiver_parent<S, E>(
    phase: OpExecPhase,
    read: impl FnOnce() -> Result<S, E>,
    read_rollback: impl FnOnce() -> Result<(S, bool), E>,
) -> Result<S, E> {
    match phase {
        OpExecPhase::Executing => read(),
        OpExecPhase::FencingRollback => match read_rollback() {
            Ok((parent, _)) => Ok(parent),
            Err(error) => Err(error),
        },
    }
}

/// Rule — Missing proof is a contradiction only for a detached authority.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict => ensures unqualified_receiver_rule(detached, verdict)))]
pub fn unqualified(detached: bool) -> ReceiverVerdict {
    if detached {
        ReceiverVerdict::Contradicted
    } else {
        ReceiverVerdict::Absent
    }
}

/// One native claim and the complete request that created it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverClaim<'a, Q> {
    pub uid: &'a str,
    pub name: &'a str,
    pub sandbox_name: Option<&'a str>,
    pub runtime_generation: u64,
    pub request: Q,
}

/// The pool claim that an attached Home still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverPool<'a, Q> {
    pub cleaned: bool,
    pub cleanup_recorded: bool,
    pub claim: Option<ReceiverClaim<'a, Q>>,
}

/// The receipt of a bound Home.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverReceipt<'a, Q> {
    pub origin: Option<ReceiverClaim<'a, Q>>,
}

/// The stored Home of one decoded Create row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverHome<'a, Q> {
    pub released: bool,
    pub receipt: Option<ReceiverReceipt<'a, Q>>,
    /// The Home's own validation for this Sandbox.
    pub is_valid: bool,
    pub pool: Option<ReceiverPool<'a, Q>>,
}

/// The stored runtime of one decoded Create row.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReceiverRuntime<'a> {
    pub provision_generation: Option<u64>,
    pub boot_id: Option<&'a str>,
}

/// Rule — A runtime names the generation of this Create. A recorded boot is 32 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures receiver_runtime_rule(runtime, generation, current)))]
pub fn receiver_runtime_is_current(runtime: ReceiverRuntime<'_>, generation: u64) -> bool {
    let same_generation = match runtime.provision_generation {
        Some(bound) => bound == generation,
        None => false,
    };
    same_generation
        && match runtime.boot_id {
            Some(boot) => lower_hex_32(boot.as_bytes()),
            None => true,
        }
}

/// Rule — The attached pool claim is the origin claim and no cleanup has begun.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    requires pool matches Some(held) ==> held.claim matches Some(claim) ==>
        crate::rules::answers_one_result_for(same_request, claim.request, origin.request),
    ensures receiver_pool_rule(pool, origin, generation, same_request, matches)
))]
pub fn receiver_pool_matches<Q>(
    pool: Option<ReceiverPool<'_, Q>>,
    origin: ReceiverClaim<'_, Q>,
    generation: u64,
    same_request: impl FnOnce(Q, Q) -> bool,
) -> bool {
    let Some(pool) = pool else {
        return false;
    };
    let Some(claim) = pool.claim else {
        return false;
    };
    !pool.cleaned
        && !pool.cleanup_recorded
        && claim.runtime_generation == generation
        && claim.uid == origin.uid
        && claim.name == origin.name
        && match (claim.sandbox_name, origin.sandbox_name) {
            (Some(held), Some(original)) => held == original,
            (None, None) => true,
            _ => false,
        }
        && same_request(claim.request, origin.request)
}

/// Rule — A receiver has an unreleased Home with its receipt and runtime, a native origin and the generation of this Create. A detached authority must also match the original allocation. An attached Home must still hold its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(verdict =>
    requires home matches Some(home) ==> home.receipt matches Some(receipt) ==>
        receipt.origin matches Some(origin) ==> home.pool matches Some(held) ==>
        held.claim matches Some(claim) ==> crate::rules::answers_one_result_for(same_request, claim.request, origin.request),
    ensures cold_receiver_rule(detached, home, runtime, generation, same_request, verdict)
))]
pub fn cold_receiver<Q>(
    detached: bool,
    home: Option<ReceiverHome<'_, Q>>,
    runtime: Option<ReceiverRuntime<'_>>,
    generation: u64,
    same_request: impl FnOnce(Q, Q) -> bool,
) -> ReceiverVerdict {
    // Without a bound Home there is nothing to contradict yet.
    let (Some(home), Some(runtime)) = (home, runtime) else {
        return ReceiverVerdict::Absent;
    };
    let Some(receipt) = home.receipt else {
        return ReceiverVerdict::Absent;
    };
    if home.released {
        return ReceiverVerdict::Absent;
    }
    let Some(origin) = receipt.origin else {
        return unqualified(detached);
    };
    if !receiver_runtime_is_current(runtime, generation) || !home.is_valid {
        return unqualified(detached);
    }
    let matches = if detached {
        origin.runtime_generation == generation
    } else {
        receiver_pool_matches(home.pool, origin, generation, same_request)
    };
    if matches {
        ReceiverVerdict::Qualified
    } else {
        unqualified(detached)
    }
}

/// How a rollback reads the Home dispatch marker of its Create.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeDispatchRead {
    Missing,
    /// The marker is a document. Without a Home there is no request to compare.
    Marker(Option<HomeMarker>),
    Other,
}

/// Rule — A missing marker means that no Home request was sent. A stored marker must belong to the exact Home.
#[cfg_attr(verus_keep_ghost, verus_spec(sent => ensures home_dispatch_rule(read, sent)))]
pub fn home_was_dispatched(read: HomeDispatchRead) -> Result<bool, ()> {
    match read {
        HomeDispatchRead::Missing => Ok(false),
        HomeDispatchRead::Marker(Some(marker)) => {
            if home_marker_is_sent(marker) {
                Ok(true)
            } else {
                Err(())
            }
        }
        HomeDispatchRead::Marker(None) | HomeDispatchRead::Other => Err(()),
    }
}
