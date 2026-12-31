//! Original identity and read admission for a revocation status.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revocation_read_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RevocationResource<I> {
    Agent(I),
    Sandbox(I),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct RevocationReference<I, O, S> {
    pub operation: O,
    pub kind: &'static str,
    pub identity: I,
    pub share: S,
    pub revision: u64,
}

/// A successful change publishes the original status identity without claiming all effects ended.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_reference_rule(resource, operation, share, revision, result)))]
pub fn revocation_reference<I, O, S>(
    resource: RevocationResource<I>,
    operation: O,
    share: S,
    revision: u64,
) -> RevocationReference<I, O, S> {
    let (kind, identity) = match resource {
        RevocationResource::Agent(identity) => ("agent", identity),
        RevocationResource::Sandbox(identity) => ("sandbox", identity),
    };
    RevocationReference {
        operation,
        kind,
        identity,
        share,
        revision,
    }
}

/// A malformed read query refuses without revealing the status identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_read_query_rule(query, result)))]
pub fn revocation_read_query<Q, E>(query: Result<Q, E>) -> Option<Q> {
    match query {
        Ok(query) => Some(query),
        Err(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RevocationReadError<E> {
    Selector(E),
    Disabled,
}

/// Validate the selected resource before observing an available revocation service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revocation_read_service_rule(selector, service, result)))]
pub fn revocation_read_service<R, S, E>(
    selector: Result<R, E>,
    service: Option<S>,
) -> Result<(R, S), RevocationReadError<E>> {
    let selector = match selector {
        Ok(selector) => selector,
        Err(error) => return Err(RevocationReadError::Selector(error)),
    };
    match service {
        Some(service) => Ok((selector, service)),
        None => Err(RevocationReadError::Disabled),
    }
}
