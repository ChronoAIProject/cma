#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("audit_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReplayDisposition {
    Exact,
    Conflicting,
}

// Rule — Only an exact audit replay may receive the success response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replay_disposition_rule(exact, result)))]
pub fn replay_disposition(exact: bool) -> ReplayDisposition {
    if exact {
        ReplayDisposition::Exact
    } else {
        ReplayDisposition::Conflicting
    }
}

// Rule — Organization scope carries an organization. A web session belongs only to the web client.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_identity_scope(organization, owner, web, web_session, result)))]
pub fn identity_scope_allowed(
    organization: bool,
    owner: Option<bool>,
    web: bool,
    web_session: bool,
) -> bool {
    let owner_valid = match owner {
        Some(valid) => organization && valid,
        None => !organization,
    };
    owner_valid && web == web_session
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindAction<'a> {
    Replay(&'a str),
    Identify,
    Conflict,
}

// Rule — An attempt with an actor uses replay matching. Only an unidentified pending attempt may acquire an actor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_bind_action(actor, pending, result)))]
pub fn bind_action(actor: Option<&str>, pending: bool) -> BindAction<'_> {
    match actor {
        Some(actor) => BindAction::Replay(actor),
        None if pending => BindAction::Identify,
        None => BindAction::Conflict,
    }
}

// Rule — Audit custody and replay require the same optional field, down to the supplied text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == same_audit_field(observed, expected)))]
pub fn field_matches(observed: Option<&str>, expected: Option<&str>) -> bool {
    match (observed, expected) {
        (Some(observed), Some(expected)) => observed == expected,
        (None, None) => true,
        _ => false,
    }
}

// Rule — A replay retains every expected field, in its original position.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_replay_fields(observed@, expected@, result)))]
pub fn replay_fields_match(observed: &[Option<&str>], expected: &[Option<&str>]) -> bool {
    if observed.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.len(), observed.len() == expected.len(),
            forall |i: int| 0 <= i < index ==> same_audit_field(observed@[i], expected@[i]),
        decreases expected.len() - index
    ))]
    while index < expected.len() {
        if !field_matches(observed[index], expected[index]) {
            return false;
        }
        index += 1;
    }
    true
}
