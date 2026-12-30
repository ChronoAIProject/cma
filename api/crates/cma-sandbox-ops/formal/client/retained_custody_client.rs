use cma_sandbox_ops::rules::{
    retained_credential_validation_needed, retained_request_route, RetainedBindingSource,
    RetainedRequestRoute,
};
use vstd::prelude::*;

verus! {
pub fn check_retained_credential_validation_rule(
    source: RetainedBindingSource,
    generation: Option<u64>,
) {
    let needed = retained_credential_validation_needed(source, generation);
    assert(needed <==> (source is Suspended && generation.is_some() && generation.unwrap() > 0));
    let suspended = retained_credential_validation_needed(RetainedBindingSource::Suspended, Some(7));
    assert(suspended); // checks retained_credential_validation_rule with retained_custody_client::check_retained_credential_validation_rule in retained_custody::retained_credential_validation_rule
    let absent = retained_credential_validation_needed(RetainedBindingSource::Suspended, None);
    assert(!absent);
    let zero = retained_credential_validation_needed(RetainedBindingSource::Suspended, Some(0));
    assert(!zero);
    let current = retained_credential_validation_needed(RetainedBindingSource::Current, Some(7));
    assert(!current);
    let foreign = retained_credential_validation_needed(RetainedBindingSource::Refused, Some(7));
    assert(!foreign);
}

pub fn check_retained_request_route_rule(generation: u64, scope: bool)
    requires generation > 0,
{
    let invalid = retained_request_route(RetainedBindingSource::Suspended, Some(7), Some(false), false);
    assert(invalid == RetainedRequestRoute::InvalidCredential); // checks retained_request_route_rule with retained_custody_client::check_retained_request_route_rule in retained_custody::retained_request_route_rule
    let no_validation = retained_request_route(RetainedBindingSource::Suspended, Some(7), None, true);
    assert(no_validation == RetainedRequestRoute::InvalidCredential);
    let zero = retained_request_route(RetainedBindingSource::Suspended, Some(0), Some(true), false);
    assert(zero == RetainedRequestRoute::InvalidCredential);
    let missing = retained_request_route(RetainedBindingSource::Suspended, None, Some(true), false);
    assert(missing == RetainedRequestRoute::InvalidCredential);
    let accepted = retained_request_route(RetainedBindingSource::Suspended, Some(generation), Some(true), scope);
    assert(scope ==> accepted == RetainedRequestRoute::Scoped);
    assert(!scope ==> accepted == RetainedRequestRoute::Historical(generation));
    let current = retained_request_route(RetainedBindingSource::Current, None, None, true);
    assert(current == RetainedRequestRoute::Rendered);
    let foreign = retained_request_route(RetainedBindingSource::Refused, Some(7), Some(true), true);
    assert(foreign == RetainedRequestRoute::Foreign);
}
}
