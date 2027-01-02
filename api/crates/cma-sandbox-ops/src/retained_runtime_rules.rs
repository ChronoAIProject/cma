//! Ordered qualification of a retained runtime adoption request.

use crate::rules::{
    exact_retained_binding_source, retained_credential_validation_needed, retained_generation,
    retained_request_route, RetainedRequestRoute, RuntimeBindingEvidence,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_runtime_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetainedRuntimePlan<'a, S, V> {
    pub generation: u64,
    pub handle: &'a str,
    pub expected_image: &'a str,
    pub image: Option<&'a str>,
    pub spec: S,
    pub reaches: V,
}

// Rule — Require generation and rendering before exact binding and credential custody, then preserve the selected reaches and retained image.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires retained_plan_answers(requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical),
    ensures retained_request_plan_rule(requested, suspended, current, credential, scoped, render, validate, scope_reaches, historical, missing, invalid, foreign, result),
))]
#[allow(clippy::too_many_arguments)]
pub fn retained_request_plan<'a, S, V, E>(
    requested: RuntimeBindingEvidence<'a>,
    suspended: Option<RuntimeBindingEvidence<'a>>,
    current: Option<RuntimeBindingEvidence<'a>>,
    credential: Option<u64>,
    scoped: bool,
    render: impl FnOnce() -> Result<(S, bool, V), E>,
    validate: impl FnOnce() -> bool,
    scope_reaches: impl FnOnce() -> V,
    historical: impl FnOnce(u64) -> V,
    missing: E,
    invalid: E,
    foreign: E,
) -> Result<RetainedRuntimePlan<'a, S, V>, E> {
    let Some(generation) = retained_generation(requested.generation) else {
        return Err(missing);
    };
    let (spec, rendered_image, rendered_reaches) = match render() {
        Ok(rendered) => rendered,
        Err(error) => return Err(error),
    };
    let image = if rendered_image { Some(requested.version) } else { None };
    let source = exact_retained_binding_source(requested, suspended, current);
    let validation = if retained_credential_validation_needed(source, credential) {
        Some(validate())
    } else {
        None
    };
    let reaches = match retained_request_route(source, credential, validation, scoped) {
        RetainedRequestRoute::Rendered => rendered_reaches,
        RetainedRequestRoute::Scoped => scope_reaches(),
        RetainedRequestRoute::Historical(cutoff) => historical(cutoff),
        RetainedRequestRoute::InvalidCredential => return Err(invalid),
        RetainedRequestRoute::Foreign => return Err(foreign),
    };
    Ok(RetainedRuntimePlan {
        generation,
        handle: requested.handle,
        expected_image: requested.version,
        image,
        spec,
        reaches,
    })
}
