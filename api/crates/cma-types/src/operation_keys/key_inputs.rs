//! Ordered inputs to the persisted operation key formats.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("key_inputs_spec.rs");

#[allow(unused_imports)]
use crate::text::proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Effect<'a> {
    Credential,
    Supervisor(&'a str),
    PoolClaim,
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures effect_fields(resource, operation, fence, kind, r)))]
pub fn effect_inputs<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    kind: Effect<'a>,
) -> [&'a str; 5] {
    let (target, action) = match kind {
        Effect::Credential => ("credential", "mint"),
        Effect::Supervisor(action) => ("supervisor", action),
        Effect::PoolClaim => ("warm_pool", "claim_lease"),
    };
    [resource, operation, fence, target, action]
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures funding_fields(resource, operation, fence, generation, r)))]
pub fn funding_inputs<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    generation: &'a str,
) -> [&'a str; 6] {
    [
        resource,
        operation,
        fence,
        "funding",
        "operation",
        generation,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures reservation_fields(parent, slot, r)))]
pub fn reservation_inputs<'a>(parent: &'a str, slot: &'a str) -> [&'a str; 4] {
    ["funding", "reservation", parent, slot]
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures provider_fields(resource, operation, fence, action, target, dispatch, r)))]
pub fn provider_inputs<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    action: &'a str,
    target: &'a str,
    dispatch: &'a str,
) -> [&'a str; 7] {
    [
        resource, operation, fence, "provider", action, target, dispatch,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures compensation_fields(resource, operation, fence, debt, action, target, r)))]
pub fn compensation_inputs<'a>(
    resource: &'a str,
    operation: &'a str,
    fence: &'a str,
    debt: &'a str,
    action: &'a str,
    target: &'a str,
) -> [&'a str; 7] {
    [
        resource,
        operation,
        fence,
        "compensation",
        debt,
        action,
        target,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures debt_fields(resource, label, fence, r@)))]
pub fn debt_input(resource: &str, label: &str, fence: &str) -> String {
    let mut input = String::new();
    input.push_str("cma:v2:debt:");
    input.push_str(resource);
    input.push(':');
    input.push_str(label);
    input.push(':');
    input.push_str(fence);
    proof! {
        reveal_strlit(":");
        assert(":"@ =~= seq![':']);
    }
    input
}
