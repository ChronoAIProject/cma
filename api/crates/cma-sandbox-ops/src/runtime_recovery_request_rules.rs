//! Refusals and source selection for retained runtime requests.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_recovery_request_rules_spec.rs");

/// Assembly may proceed with a reservation only after the actual read succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reserved_request_read_rule(observed, refusal, result),
))]
pub fn reserved_request_read<T, E, R>(observed: Result<T, E>, refusal: R) -> Result<T, R> {
    match observed {
        Ok(value) => Ok(value),
        Err(_) => Err(refusal),
    }
}

/// With no recorded recovery state, retain the existing request unchanged.
/// Otherwise only the validated original state may supply its provider generation.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures recovery_request_source_rule(observed, source),
))]
pub fn recovery_request_source<T, E>(
    observed: Option<(T, Result<(), E>)>,
) -> Result<Option<T>, RetainedRequestRefusal> {
    match observed {
        None => Ok(None),
        Some((state, Ok(()))) => Ok(Some(state)),
        Some((_, Err(_))) => Err(RetainedRequestRefusal::Allocation),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RetainedRequestRefusal {
    Generation,
    Credential,
    Foreign,
    Reservation,
    Allocation,
    Source,
}

/// The receiving API exposes the original diagnostic for each refused request.
#[cfg_attr(verus_keep_ghost, verus_spec(message =>
    ensures retained_request_diagnostic_rule(refusal, message),
))]
pub fn retained_request_diagnostic(refusal: RetainedRequestRefusal) -> &'static str {
    match refusal {
        RetainedRequestRefusal::Generation => "retained runtime generation is absent",
        RetainedRequestRefusal::Credential => "suspended runtime credential scope is absent",
        RetainedRequestRefusal::Foreign => "retained runtime binding is not current or suspended",
        RetainedRequestRefusal::Reservation => "failed recovery reservation changed",
        RetainedRequestRefusal::Allocation => "admitted recovery allocation changed",
        RetainedRequestRefusal::Source => "recovery allocation has no exact retained source",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ReservedRequestRoute {
    ReadLegacy,
    ReadBinding(u64),
    Absent,
}

// Rule — Only an absent reservation asks the legacy model whether its ceiling can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(route =>
    ensures reserved_request_route_rule(reserved, legacy, ceiling, route),
))]
pub fn reserved_request_route(
    reserved: Option<u64>,
    legacy: Option<bool>,
    ceiling: u64,
) -> ReservedRequestRoute {
    if reserved.is_none() && legacy.is_none() {
        return ReservedRequestRoute::ReadLegacy;
    }
    match crate::review_rules::reserved_generation(reserved, legacy == Some(true), ceiling) {
        Some(generation) => ReservedRequestRoute::ReadBinding(generation),
        None => ReservedRequestRoute::Absent,
    }
}

// Rule — The original runtime binding must still be available for a reserved recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reserved_request_binding_rule(observed, result),
))]
pub fn reserved_request_binding<T>(observed: Option<T>) -> Result<T, RetainedRequestRefusal> {
    match observed {
        Some(binding) => Ok(binding),
        None => Err(RetainedRequestRefusal::Reservation),
    }
}

// Rule — Reinstate only the exact rendered request at the same retained image.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures reserved_recovery_generation_rule(current, original, target, retained, generation, result),
))]
pub fn reserved_recovery_generation(
    current: &[crate::runtime_authority_rules::AuthorityField<'_>],
    original: &[crate::runtime_authority_rules::AuthorityField<'_>],
    target: Option<&str>,
    retained: &str,
    generation: u64,
) -> Result<u64, RetainedRequestRefusal> {
    if crate::runtime_authority_rules::exact_reserved_recovery(current, original, target, retained)
    {
        Ok(generation)
    } else {
        Err(RetainedRequestRefusal::Reservation)
    }
}

// Rule — Use the validated provider generation only for the actual suspended binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures validated_recovery_generation_rule(source, requested, suspended, result),
))]
pub fn validated_recovery_generation(
    source: u64,
    requested: crate::rules::RuntimeBindingEvidence<'_>,
    suspended: Option<crate::rules::RuntimeBindingEvidence<'_>>,
) -> Result<u64, RetainedRequestRefusal> {
    match crate::rules::exact_recovery_source_generation(source, requested, suspended) {
        Some(generation) => Ok(generation),
        None => Err(RetainedRequestRefusal::Source),
    }
}
