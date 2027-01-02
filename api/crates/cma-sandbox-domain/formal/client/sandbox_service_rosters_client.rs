use cma_sandbox_domain::{
    sandbox_service_rosters::{grants::*, scope::*, *},
    SandboxModelError,
};
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_service_roster_order(ordered: &[ServiceId], repeated: &[ServiceId])
    requires service_order_prefix(ordered, ordered@.len() as int),
        !service_order_prefix(repeated, repeated@.len() as int),
{
    let exact = service_roster_ordered(ordered);
    let repeated = service_roster_ordered(repeated);
    assert(exact && !repeated && service_roster_distinct(ordered)); // checks service_roster_order_result with sandbox_service_rosters_client::check_service_roster_order in sandbox_service_rosters::service_rosters_use_exact_membership_and_order
}

pub fn check_service_roster_membership(services: &[ServiceId], present: &str, absent: &str)
    requires service_member(services, present@), !service_member(services, absent@),
{
    let exact = service_roster_contains(services, present);
    let wrong = service_roster_contains(services, absent);
    assert(exact && !wrong); // checks service_roster_membership_result with sandbox_service_rosters_client::check_service_roster_membership in sandbox_service_rosters::service_rosters_use_exact_membership_and_order
}

pub fn check_earlier_grant_membership(prior: &[StoredServiceGrant<'_>], present: &str, absent: &str)
    requires earlier_grant_member(prior, present@), !earlier_grant_member(prior, absent@),
{
    let duplicate = earlier_grant_contains(prior, present);
    let new = earlier_grant_contains(prior, absent);
    assert(duplicate && !new); // checks earlier_grant_membership_result with sandbox_service_rosters_client::check_earlier_grant_membership in sandbox_service_rosters::legacy_grants_bind_original_scope_and_history
}

pub fn check_legacy_grant_roster(
    reaches: &[ServiceId], prior: &[StoredServiceGrant<'_>], fresh: &[ServiceId], duplicate: &[ServiceId],
)
    requires
        service_order_prefix(fresh, fresh@.len() as int),
        new_grant_prefix(reaches, prior, fresh, fresh@.len() as int),
        !new_grant_prefix(reaches, prior, duplicate, duplicate@.len() as int),
{
    let accepted = legacy_grant_roster_valid(reaches, prior, fresh);
    let refused = legacy_grant_roster_valid(reaches, prior, duplicate);
    assert(accepted && !refused && service_roster_distinct(fresh)); // checks legacy_grant_roster_result with sandbox_service_rosters_client::check_legacy_grant_roster in sandbox_service_rosters::legacy_grants_bind_original_scope_and_history
}

pub fn check_legacy_grants(
    parent: LegacyServiceParent<'_>, accepted: &[StoredServiceGrant<'_>], refused: &[StoredServiceGrant<'_>],
)
    requires
        legacy_grant_history_accepted(parent, accepted),
        !legacy_grant_history_accepted(parent, refused),
{
    let fresh = validate_legacy_service_grants(parent, accepted);
    let absent = validate_legacy_service_grants(parent, &[]);
    let wrong = validate_legacy_service_grants(parent, refused);
    assert(fresh is Ok && absent is Ok && wrong == Err(SandboxModelError::InvalidValue { field: "sandbox.service_access" })); // checks legacy_service_grants_result with sandbox_service_rosters_client::check_legacy_grants in sandbox_service_rosters::legacy_grants_bind_original_scope_and_history
}

pub fn check_scope_names(exact: &[ServiceId], oversized: &[ServiceId], malformed: &[ServiceId])
    requires scope_service_names_valid(exact), oversized@.len() == 33,
        !scope_service_names_valid(malformed),
{
    let valid = scope_service_names(exact);
    let over = scope_service_names(oversized);
    let empty = scope_service_names(&[]);
    let bad = scope_service_names(malformed);
    assert(valid && !over && !empty && !bad); // checks scope_service_names_result with sandbox_service_rosters_client::check_scope_names in sandbox_service_rosters::revised_service_scope_checks_the_exact_retained_fields
}

pub fn check_scope_connection(
    services: &[ServiceId], exact: ScopeConnection<'_>, foreign: ScopeConnection<'_>,
)
    requires scope_connection_matches(services, Some(exact)),
        !scope_connection_matches(services, Some(foreign)),
{
    let absent = scope_connection_valid(services, None);
    let found = scope_connection_valid(services, Some(exact));
    let refused = scope_connection_valid(services, Some(foreign));
    assert(absent && found && !refused); // checks scope_connection_result with sandbox_service_rosters_client::check_scope_connection in sandbox_service_rosters::revised_service_scope_checks_the_exact_retained_fields
}

pub fn check_runtime_names(current: &[ServiceId], malformed: &[ServiceId])
    requires runtime_service_prefix_valid(current, current@.len() as int),
        !runtime_service_prefix_valid(malformed, malformed@.len() as int),
{
    let exact = scope_runtime_services_valid(current);
    let empty = scope_runtime_services_valid(&[]);
    let wrong = scope_runtime_services_valid(malformed);
    assert(exact && empty && !wrong); // checks scope_runtime_services_result with sandbox_service_rosters_client::check_runtime_names in sandbox_service_rosters::revised_service_scope_checks_the_exact_retained_fields
}

pub fn check_revised_scope(parent: ServiceScopeParent<'_>, present: StoredServiceScope<'_>)
    requires revised_service_scope_valid(parent, present),
{
    let original = validate_revised_service_scope(parent, None);
    let valid = validate_revised_service_scope(parent, Some(present));
    let wrong = validate_revised_service_scope(ServiceScopeParent { last_grant: Some(present.floor), ..parent }, Some(present));
    assert(original is Ok && valid is Ok && wrong == Err(SandboxModelError::InvalidValue { field: "sandbox.service_scope" })); // checks sandbox_revised_scope_result with sandbox_service_rosters_client::check_revised_scope in sandbox_service_rosters::revised_service_scope_checks_the_exact_retained_fields
}

}
