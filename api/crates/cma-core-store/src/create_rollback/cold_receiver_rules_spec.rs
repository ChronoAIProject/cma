use crate::retained_provider_readback::revive_dispatch_rules::lower_hex_32_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn unqualified_receiver_rule(detached: bool, verdict: ReceiverVerdict) -> bool {
    &&& !(verdict is Qualified)
    &&& (verdict is Contradicted) == detached
}

pub open spec fn cold_create_rule(kind: MajorOpKind, cold: bool) -> bool {
    cold <==> kind is ProvisionSandbox
}

#[verifier::prophetic]
pub open spec fn receiver_marker_rule<D, F: Fn(D, D) -> bool>(
    detached: bool, observed: Option<D>, plain: D, journaled: D, same: F, verdict: ReceiverVerdict,
) -> bool {
    match verdict {
        ReceiverVerdict::Qualified => observed matches Some(stored)
            && (same.ensures((stored, plain), true) || same.ensures((stored, journaled), true)),
        _ => {
            &&& unqualified_receiver_rule(detached, verdict)
            &&& observed matches Some(stored) ==>
                same.ensures((stored, plain), false) && same.ensures((stored, journaled), false)
        },
    }
}

#[verifier::prophetic]
pub open spec fn receiver_parent_rule<S, E, F: FnOnce() -> Result<S, E>, G: FnOnce() -> Result<(S, bool), E>>(
    phase: OpExecPhase, read: F, read_rollback: G, parent: Result<S, E>,
) -> bool {
    match phase {
        OpExecPhase::Executing => read.ensures((), parent),
        OpExecPhase::FencingRollback => exists|proved: Result<(S, bool), E>| #[trigger] read_rollback.ensures((), proved)
            && match proved {
                Ok((stored, _)) => parent == Ok::<S, E>(stored),
                Err(error) => parent == Err::<S, E>(error),
            },
    }
}

pub open spec fn same_name_rule(left: Option<&str>, right: Option<&str>) -> bool {
    match (left, right) {
        (Some(one), Some(other)) => one@ == other@,
        _ => left is None && right is None,
    }
}

pub open spec fn receiver_runtime_rule(runtime: ReceiverRuntime<'_>, generation: u64, current: bool) -> bool {
    current <==> {
        &&& runtime.provision_generation == Some(generation)
        &&& runtime.boot_id matches Some(boot) ==> lower_hex_32_rule(boot.spec_bytes(), true)
    }
}

pub open spec fn held_claim_is_origin<Q>(
    pool: Option<ReceiverPool<'_, Q>>, origin: ReceiverClaim<'_, Q>, generation: u64,
) -> bool {
    pool matches Some(held) && held.claim matches Some(claim) && {
        &&& !(held.cleaned || held.cleanup_recorded)
        &&& generation == claim.runtime_generation
        &&& origin.uid@ == claim.uid@ && origin.name@ == claim.name@
        &&& same_name_rule(origin.sandbox_name, claim.sandbox_name)
    }
}

#[verifier::prophetic]
pub open spec fn receiver_pool_rule<Q, F: FnOnce(Q, Q) -> bool>(
    pool: Option<ReceiverPool<'_, Q>>, origin: ReceiverClaim<'_, Q>, generation: u64, same_request: F, matches: bool,
) -> bool {
    if held_claim_is_origin(pool, origin, generation) {
        same_request.ensures(((pool->0).claim->0.request, origin.request), matches)
    } else {
        !matches
    }
}

pub open spec fn receiver_is_bound<Q>(
    home: Option<ReceiverHome<'_, Q>>, runtime: Option<ReceiverRuntime<'_>>,
) -> bool {
    home matches Some(stored) && !stored.released && stored.receipt is Some && runtime is Some
}

#[verifier::prophetic]
pub open spec fn cold_receiver_rule<Q, F: FnOnce(Q, Q) -> bool>(
    detached: bool, home: Option<ReceiverHome<'_, Q>>, runtime: Option<ReceiverRuntime<'_>>, generation: u64,
    same_request: F, verdict: ReceiverVerdict,
) -> bool {
    if !receiver_is_bound(home, runtime) {
        verdict is Absent
    } else {
        let stored = home->0;
        let origin = (stored.receipt->0).origin;
        let current = origin is Some && stored.is_valid && receiver_runtime_rule(runtime->0, generation, true);
        let qualified = verdict is Qualified;
        &&& qualified || unqualified_receiver_rule(detached, verdict)
        &&& if !current {
            !qualified
        } else if detached {
            qualified == ((origin->0).runtime_generation == generation)
        } else {
            receiver_pool_rule(stored.pool, origin->0, generation, same_request, qualified)
        }
    }
}

pub open spec fn home_dispatch_rule(read: HomeDispatchRead, sent: Result<bool, ()>) -> bool {
    match read {
        HomeDispatchRead::Missing => sent == Ok::<bool, ()>(false),
        HomeDispatchRead::Marker(Some(marker)) => if marker is Foreign { sent is Err } else { sent == Ok::<bool, ()>(true) },
        _ => sent is Err,
    }
}

} // verus!
