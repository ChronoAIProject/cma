use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn control_character(scalar: char) -> bool {
    (scalar as u32) < 32 || 127 <= (scalar as u32) < 160
}

pub open spec fn has_control_character(text: Seq<char>) -> bool {
    exists|i: int| 0 <= i < text.len() && control_character(#[trigger] text[i])
}

pub open spec fn resume_notice_rule(notice: Option<&str>, valid: bool) -> bool {
    valid <==> match notice {
        None => true,
        Some(text) => has_non_whitespace(text@) && vstd::utf8::encode_utf8(text@).len() <= 512 && !has_control_character(text@),
    }
}

pub open spec fn home_recovery_rule(
    recorded: &str, attached: Option<&str>, source_generation: u64, high_water: u64, notice: Option<&str>, valid: bool,
) -> bool {
    valid <==> {
        &&& attached matches Some(present) && present@ == recorded@
        &&& 1 <= source_generation <= high_water
        &&& resume_notice_rule(notice, true)
    }
}

pub open spec fn retained_claim_rule(released: bool, pool: Option<(bool, bool)>, retained: bool) -> bool {
    !retained <==> released || (pool matches Some((cleaned, cleanup_started)) && (cleaned || cleanup_started))
}

/// A populated record compares its held claim. Without a record, keep the exact receipt result.
#[verifier::prophetic]
pub open spec fn native_claim_has_one_answer<C, Q, E, F: FnOnce(&C, Q) -> bool, G: FnOnce() -> Result<Option<C>, E>>(
    pool: Option<(Option<C>, Q)>, same_request: F, received: G,
) -> bool {
    match pool {
        Some((Some(held), request)) => {
            &&& same_request.requires((&held, request))
            &&& (same_request.ensures((&held, request), true) || same_request.ensures((&held, request), false))
            &&& !(same_request.ensures((&held, request), true) && same_request.ensures((&held, request), false))
        },
        Some((None, _)) => true,
        None => {
            &&& received.requires(())
            &&& exists |answer: Result<Option<C>, E>| #[trigger] received.ensures((), answer)
            &&& forall |first: Result<Option<C>, E>, second: Result<Option<C>, E>|
                #[trigger] received.ensures((), first) && #[trigger] received.ensures((), second)
                    ==> first == second
        },
    }
}

#[verifier::prophetic]
pub open spec fn native_claim_rule<C, Q, E, F: FnOnce(&C, Q) -> bool, G: FnOnce() -> Result<Option<C>, E>>(
    pool: Option<(Option<C>, Q)>, same_request: F, received: G, claim: Result<Option<C>, E>,
) -> bool {
    match pool {
        None => received.ensures((), claim),
        Some((None, _)) => claim == Ok::<Option<C>, E>(None),
        Some((Some(held), request)) => exists|same: bool| #[trigger] same_request.ensures((&held, request), same)
            && claim == Ok::<Option<C>, E>(if same { Some(held) } else { None }),
    }
}

pub open spec fn received_claim_rule(name: &str, uid: &str, resource_version: &str, sandbox_uid: &str, named: bool) -> bool {
    named <==> name@.len() > 0 && uid@.len() > 0 && resource_version@.len() > 0 && sandbox_uid@.len() > 0
}

pub open spec fn unpublished_runtime_rule<E>(recorded: Option<(Result<(), E>, bool)>, stopped: Result<bool, E>) -> bool {
    match recorded {
        None => stopped == Ok::<bool, E>(true),
        Some((Ok(_), quiet)) => stopped == Ok::<bool, E>(quiet),
        Some((Err(error), _)) => stopped == Err::<bool, E>(error),
    }
}

pub open spec fn retained_runtime_rule<T>(current: Option<T>, suspended: Option<T>, retained: Option<T>) -> bool {
    match current {
        Some(_) => retained == current,
        None => retained == suspended,
    }
}

pub open spec fn retained_home_resume_permit_rule(
    stopped: (&str, &str), proposed: (&str, &str), accepted: bool,
) -> bool {
    accepted <==> stopped.0@ == proposed.0@ && stopped.1@ == proposed.1@
}

#[verifier::prophetic]
pub open spec fn revive_home_rule<L, H, F: FnOnce(L, L) -> bool, G: FnOnce(H, H) -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, lease: (Option<L>, L), home: (Option<H>, H),
    same_lease: F, same_home: G, held: bool,
) -> bool {
    let present = kind is ReviveSandbox && phase is Executing && lease.0 is Some && home.0 is Some;
    &&& held ==> present && same_lease.ensures((lease.0->0, lease.1), true)
        && same_home.ensures((home.0->0, home.1), true)
    &&& !held ==> !present || same_lease.ensures((lease.0->0, lease.1), false)
        || same_home.ensures((home.0->0, home.1), false)
}

#[verifier::prophetic]
pub open spec fn revive_home_comparisons_one_answer<L, H, F: FnOnce(L, L) -> bool, G: FnOnce(H, H) -> bool>(
    kind: MajorOpKind, phase: OpExecPhase, lease: (Option<L>, L), home: (Option<H>, H),
    same_lease: F, same_home: G,
) -> bool {
    if kind is ReviveSandbox && phase is Executing && lease.0 is Some && home.0 is Some {
        let lease_pair = (lease.0->0, lease.1);
        let home_pair = (home.0->0, home.1);
        &&& same_lease.requires(lease_pair)
        &&& !(same_lease.ensures(lease_pair, true) && same_lease.ensures(lease_pair, false))
        &&& same_lease.ensures(lease_pair, true) ==> (
            same_home.requires(home_pair)
            && !(same_home.ensures(home_pair, true) && same_home.ensures(home_pair, false)))
    } else {
        true
    }
}


pub open spec fn observed_home_recovery_result<E>(
    recorded: &str, attached: Option<Result<&str, E>>, source_generation: u64,
    high_water: u64, notice: Option<&str>, valid: bool,
) -> bool {
    match attached {
        Some(Ok(attached)) => home_recovery_rule(recorded, Some(attached), source_generation, high_water, notice, valid),
        None | Some(Err(_)) => !valid,
    }
}

pub open spec fn home_quiescence_result<E>(
    recorded: Option<(Result<(), E>, bool)>, not_stopped: E, result: Result<(), E>,
) -> bool {
    match recorded {
        None | Some((Ok(()), true)) => result == Ok::<(), E>(()),
        Some((Ok(()), false)) => result == Err::<(), E>(not_stopped),
        Some((Err(error), _)) => result == Err::<(), E>(error),
    }
}

pub open spec fn received_home_claim_result<'e, C, E>(
    receipt: Option<&'e Result<(), E>>, authority: Option<Option<(C, &str, &str, &str, &str)>>,
    request: Option<&'e Result<(), E>>, result: Result<ReceivedHomeClaim<C>, &'e E>,
) -> bool {
    match receipt {
        None => result == Ok::<ReceivedHomeClaim<C>, &E>(ReceivedHomeClaim::Refused),
        Some(receipt) => match *receipt {
            Err(error) => result is Err && *result->Err_0 == error,
            Ok(_) => match authority {
                None => result == Ok::<ReceivedHomeClaim<C>, &E>(ReceivedHomeClaim::ReadAuthority),
                Some(None) => result == Ok::<ReceivedHomeClaim<C>, &E>(ReceivedHomeClaim::Refused),
                Some(Some((claim, name, uid, version, sandbox_uid))) => match request {
                    None => result == Ok::<ReceivedHomeClaim<C>, &E>(ReceivedHomeClaim::ReadRequest(claim)),
                    Some(request) => match *request {
                        Err(error) => result is Err && *result->Err_0 == error,
                        Ok(_) if name@.len() > 0 && uid@.len() > 0 && version@.len() > 0 && sandbox_uid@.len() > 0 =>
                            result == Ok::<ReceivedHomeClaim<C>, &E>(ReceivedHomeClaim::Accepted(claim)),
                        Ok(_) => result == Ok::<ReceivedHomeClaim<C>, &E>(ReceivedHomeClaim::Refused),
                    },
                },
            },
        },
    }
}

} // verus!
