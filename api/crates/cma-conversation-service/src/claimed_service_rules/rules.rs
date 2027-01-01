//! Personal-claim admission before the exact durable claim and time recheck.

use cma_conversation_types::sandbox::agent_io::AgentResponseStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CallerSubject<'a>(pub &'a str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredOwner<'a> {
    Person(&'a str),
    Organization,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum StoredActor<'a> {
    Human(&'a str),
    Api {
        subject: &'a str,
        delegation: Option<&'a str>,
    },
    Trigger,
    Channel,
}

// Rule — Personal execution requires the exact original person, a direct actor and no continuation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures personal_claim_rule(caller, owner, actor, continuation, result)))]
pub fn personal_claim<T>(
    caller: CallerSubject<'_>,
    owner: StoredOwner<'_>,
    actor: StoredActor<'_>,
    continuation: Option<&T>,
) -> bool {
    if continuation.is_some() {
        return false;
    }
    let StoredOwner::Person(subject) = owner else {
        return false;
    };
    if caller.0 != subject {
        return false;
    }
    match actor {
        StoredActor::Human(actor)
        | StoredActor::Api {
            subject: actor,
            delegation: None,
        } => actor == caller.0,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(PartialEq, Eq)]
pub enum ClaimAdmission<'a, T> {
    Conflict,
    Execute(&'a T),
}

// Rule — Only the observed claim after a successful live lease check may execute a fresh dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_claim_rule(checked, dispatch, result)))]
pub fn admitted_claim<'a, T, D, E>(
    checked: Result<&'a T, E>,
    dispatch: Option<&D>,
) -> ClaimAdmission<'a, T> {
    match (checked, dispatch) {
        (Ok(claim), None) => ClaimAdmission::Execute(claim),
        _ => ClaimAdmission::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum DeferredClaimRefusal {
    Corrupt,
    Conflict,
}

// Rule — A corrupt ledger takes precedence. Validated commands can request authority only before dispatch and before a terminal response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deferred_claim_rule(checked, dispatch, status, result)))]
pub fn deferred_claim<E, D>(
    checked: Result<(), E>,
    dispatch: Option<&D>,
    status: AgentResponseStatus,
) -> Result<(), DeferredClaimRefusal> {
    if checked.is_err() {
        return Err(DeferredClaimRefusal::Corrupt);
    }
    if dispatch.is_some() || status.is_terminal() {
        return Err(DeferredClaimRefusal::Conflict);
    }
    Ok(())
}
