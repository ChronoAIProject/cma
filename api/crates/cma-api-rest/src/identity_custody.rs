//! Decisions at the authenticated legacy request and command boundary.

use cma_types::{authz::Authorization, resource_access::ResourceActor};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_custody_spec.rs");

/// Keep the exact middleware value, or return its specific refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_observation_rule(value, refusal, result)))]
pub fn required_observation<T, E>(value: Option<T>, refusal: E) -> Result<T, E> {
    match value {
        Some(value) => Ok(value),
        None => Err(refusal),
    }
}

/// An omitted authorization grants no capabilities.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures middleware_authorization_rule(observed, result)))]
pub fn middleware_authorization(observed: Option<Authorization>) -> Authorization {
    match observed {
        Some(authorization) => authorization,
        None => Authorization::none(),
    }
}

/// Optional legacy authentication converts the required extraction refusal to absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_caller_rule(observed, result)))]
pub fn optional_caller<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(caller) => Some(caller),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ResourceExtraction {
    Absent,
    Required,
}

/// Only an absent context may skip required authentication.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures optional_resource_rule(context_present, result)))]
pub fn optional_resource(context_present: bool) -> ResourceExtraction {
    if context_present {
        ResourceExtraction::Required
    } else {
        ResourceExtraction::Absent
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RequestHandoff<P, D> {
    ScopedWithDrain(P, D),
    Scoped(P),
    Unscoped(Option<D>),
}

/// Preserve the permit and drain exactly as captured, including an unused drain's lifetime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_handoff_rule(permit, drain, result)))]
pub fn request_handoff<P, D>(permit: Option<P>, drain: Option<D>) -> RequestHandoff<P, D> {
    match (permit, drain) {
        (Some(permit), Some(drain)) => RequestHandoff::ScopedWithDrain(permit, drain),
        (Some(permit), None) => RequestHandoff::Scoped(permit),
        (None, drain) => RequestHandoff::Unscoped(drain),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyCommandSource {
    UserInterface,
    Api,
}

/// Select the legacy submission source from the caller's actual attribution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_command_source_rule(actor, result)))]
pub fn legacy_command_source(actor: &ResourceActor) -> Option<LegacyCommandSource> {
    match actor {
        ResourceActor::Human { .. } => Some(LegacyCommandSource::UserInterface),
        ResourceActor::Api {
            delegation_id: None,
            ..
        } => Some(LegacyCommandSource::Api),
        _ => None,
    }
}

/// Borrow the public identity and ordering fields of a command receipt.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LegacyCommandReceipt<'a> {
    pub command_id: &'a str,
    pub agent_id: &'a str,
    pub response_id: Option<&'a str>,
    pub admitted_at: &'a str,
    pub agent_order: u64,
    pub event_cursor: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyCommandBinding {
    WrongReceipt,
    Bound(u64, u64),
    Unbound,
}

/// A binding is usable only for the original receipt and with both cursors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_command_binding_rule(
    original, observed, turn, operation, result
)))]
pub fn legacy_command_binding(
    original: LegacyCommandReceipt<'_>,
    observed: LegacyCommandReceipt<'_>,
    turn: Option<u64>,
    operation: Option<u64>,
) -> LegacyCommandBinding {
    let same_response = match (original.response_id, observed.response_id) {
        (Some(original), Some(observed)) => original == observed,
        (None, None) => true,
        _ => false,
    };
    if original.command_id != observed.command_id
        || original.agent_id != observed.agent_id
        || !same_response
        || original.admitted_at != observed.admitted_at
        || original.agent_order != observed.agent_order
        || original.event_cursor != observed.event_cursor
    {
        return LegacyCommandBinding::WrongReceipt;
    }
    if let (Some(turn), Some(operation)) = (turn, operation) {
        LegacyCommandBinding::Bound(turn, operation)
    } else {
        LegacyCommandBinding::Unbound
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LegacyCommandKey<'a> {
    Generate,
    Retain(&'a str),
    Refuse,
}

/// Select the legacy idempotency header before validating the resulting key.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_command_key_rule(
    count, first, result
)))]
pub fn legacy_command_key<E>(count: usize, first: Option<Result<&str, E>>) -> LegacyCommandKey<'_> {
    if count > 1 {
        return LegacyCommandKey::Refuse;
    }
    match first {
        None => LegacyCommandKey::Generate,
        Some(Ok(key)) => LegacyCommandKey::Retain(key),
        Some(Err(_)) => LegacyCommandKey::Refuse,
    }
}

/// Compare the actual subjects and the ordered grants retained for each caller.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires grant_iterator_laws(&request_grants), grant_iterator_laws(&context_grants),
        vstd::std_specs::iter::IteratorSpec::decrease(&request_grants) is Some,
    ensures request_caller_identity_rule(
        request_subject@, grant_iterator_items(&request_grants),
        context_subject@, grant_iterator_items(&context_grants), result,
    ),
))]
pub fn same_request_caller<R, C>(
    request_subject: &str,
    request_grants: R,
    context_subject: &str,
    context_grants: C,
) -> bool
where
    R: Iterator<Item = cma_types::Capability>,
    C: Iterator<Item = cma_types::Capability>,
{
    if request_subject != context_subject {
        return false;
    }

    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof_decl! {
        let ghost requested = grant_iterator_items(&request_grants);
        let ghost retained = grant_iterator_items(&context_grants);
        let ghost mut index: int = 0;
    }
    let mut request = request_grants;
    let mut context = context_grants;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            grant_iterator_laws(&request), grant_iterator_laws(&context),
            vstd::std_specs::iter::IteratorSpec::decrease(&request) is Some,
            requested == grant_iterator_items(&request_grants),
            retained == grant_iterator_items(&context_grants),
            request_subject@ == context_subject@,
            0 <= index <= requested.len(), index <= retained.len(),
            grant_iterator_items(&request) == requested.skip(index),
            grant_iterator_items(&context) == retained.skip(index),
            requested.take(index) == retained.take(index),
        decreases vstd::std_specs::iter::IteratorSpec::decrease(&request).unwrap()
    ))]
    loop {
        let request_grant = request.next();
        let context_grant = context.next();
        match (request_grant, context_grant) {
            (None, None) => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(index == requested.len() && index == retained.len());
                    assert(requested.take(index) == retained.take(index));
                    vstd::assert_seqs_equal!(requested.take(index) == requested);
                    vstd::assert_seqs_equal!(retained.take(index) == retained);
                    assert(requested == retained);
                }
                return true;
            }
            (Some(request_grant), Some(context_grant)) if request_grant == context_grant => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(requested[index] == retained[index]);
                    vstd::assert_seqs_equal!(grant_iterator_items(&request) == requested.skip(index + 1));
                    vstd::assert_seqs_equal!(grant_iterator_items(&context) == retained.skip(index + 1));
                    vstd::assert_seqs_equal!(requested.take(index + 1) == retained.take(index + 1));
                    index = index + 1;
                }
            }
            _ => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(requested != retained);
                }
                return false;
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandInputRefusal {
    MissingCredential,
    MissingService,
}

/// Test the credential before the service, and forward both unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures command_inputs_rule(credential, service, result)))]
pub fn command_inputs<C, S>(
    credential: Option<C>,
    service: Option<S>,
) -> Result<(C, S), CommandInputRefusal> {
    let Some(credential) = credential else {
        return Err(CommandInputRefusal::MissingCredential);
    };
    let Some(service) = service else {
        return Err(CommandInputRefusal::MissingService);
    };
    Ok((credential, service))
}
