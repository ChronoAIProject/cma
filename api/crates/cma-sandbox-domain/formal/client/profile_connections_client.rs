use cma_sandbox_contract::agent_provider::ModelConnectionServices;
use cma_sandbox_domain::profiles::connection_rules::{
    add_remaining_grants, append_profile_grant_model_requirement, append_profile_model_requirement,
    integration_service_names, profile_grant_integrations, profile_has_service, provider_service,
    scoped_grant_names, service_in,
};
use cma_sandbox_domain::profiles::ModelAccess;
use cma_types::ServiceId;
use vstd::prelude::*;

verus! {

pub fn check_integration_service_names(
    provider: ModelConnectionServices,
    scope: &ServiceId,
    managed: &ServiceId,
)
    requires
        scope.0@ != provider.managed@,
        scope.0@ != provider.legacy_managed@,
        scope.0@ != provider.subscription@,
        managed.0@ == provider.managed@,
{
    let scopes = [
        ServiceId(scope.0.clone()),
        ServiceId(managed.0.clone()),
        ServiceId(scope.0.clone()),
    ];
    let selected = integration_service_names(&scopes, provider);
    proof {
        let a = scopes@[0];
        let b = scopes@[1];
        let c = scopes@[2];
        let retain = |id: ServiceId| !provider_service(provider, id.0@);
        let none = Seq::<ServiceId>::empty();
        let first = none.push(a);
        let pair = first.push(b);
        let all = pair.push(c);
        assert(scopes@ =~= all);
        assert(retain(a) && !retain(b) && retain(c));
        none.lemma_filter_push(a, retain);
        first.lemma_filter_push(b, retain);
        pair.lemma_filter_push(c, retain);
        assert(all.filter(retain) =~= seq![a, c]);
        let mapped = selected@.map_values(|id: &ServiceId| *id);
        assert(mapped.len() == selected@.len());
        assert forall|i: int| 0 <= i < selected@.len() implies #[trigger] mapped[i] == *selected@[i] by { }

    }
    assert(selected@.len() == 2 && selected@[0].0@ == scope.0@ && selected@[1].0@ == scope.0@); // checks integration_service_projection with profile_connections_client::check_integration_service_names in profile_snapshot_boundary::profile_integration_filters_provider_without_reordering
}


pub fn check_profile_model_requirement(
    mut services: Vec<ServiceId>,
    access: ModelAccess,
    provider: ModelConnectionServices,
) {
    let ghost original = services@;
    let ghost expected = if access is OwnCredentials { provider.subscription@ } else { provider.managed@ };
    append_profile_model_requirement(&mut services, access, provider);
    assert(services@.len() == original.len() + 1 && services@.take(original.len() as int) =~= original && services@.last().0@ == expected); // checks profile_model_requirement_added with profile_connections_client::check_profile_model_requirement in profile_snapshot_boundary::profile_connections_append_the_exact_provider
}


pub fn check_profile_service_lookup(
    service: &ServiceId,
    id: &str,
) {
    let singleton = [ServiceId(service.0.clone())];
    let found = profile_has_service(&singleton, id);
    let missing = profile_has_service(&[], id);
    assert(!missing && found == (service.0@ == id@)); // checks profile_has_service_rule with profile_connections_client::check_profile_service_lookup in profile_snapshot_boundary::profile_grants_keep_scope_order_and_required_routes
}

pub fn check_profile_grant_model_requirement(
    mut services: Vec<ServiceId>,
    access: ModelAccess,
    provider: ModelConnectionServices,
) {
    let ghost original = services@;
    let ghost expected = if access is OwnCredentials { provider.subscription@ } else { provider.managed@ };
    append_profile_grant_model_requirement(&mut services, access, provider, &[]);
    assert(services@.len() == original.len() + 1 && services@.take(original.len() as int) =~= original && services@.last().0@ == expected); // checks profile_grant_model_requirement_added with profile_connections_client::check_profile_grant_model_requirement in profile_snapshot_boundary::profile_grants_keep_scope_order_and_required_routes
}

pub fn check_profile_grant_integrations(
    first: &ServiceId,
    extra: &ServiceId,
    provider: ModelConnectionServices,
)
    requires
        first.0@ != extra.0@,
        first.0@ != provider.managed@,
        first.0@ != provider.legacy_managed@,
        first.0@ != provider.subscription@,
        extra.0@ != provider.managed@,
        extra.0@ != provider.legacy_managed@,
        extra.0@ != provider.subscription@,
{
    let scopes = [ServiceId(first.0.clone()), ServiceId(first.0.clone())];
    let grants = [ServiceId(first.0.clone()), ServiceId(extra.0.clone()), ServiceId(extra.0.clone())];
    let selected = profile_grant_integrations(&scopes, &grants, provider);
    proof {
        let original_scope = scopes@[0];
        let duplicate = scopes@[1];
        let scope_grant = grants@[0];
        let extra_grant = grants@[1];
        let extra_duplicate = grants@[2];
        assert(scopes@ =~= seq![original_scope, duplicate]);
        assert(grants@ =~= seq![scope_grant, extra_grant, extra_duplicate]);
        assert(service_in(grants@, first.0@)) by { assert(grants@[0].0@ == first.0@); }
        let included = |row: ServiceId| !provider_service(provider, row.0@)
            && service_in(grants@, row.0@);
        let none = Seq::<ServiceId>::empty();
        let head = none.push(original_scope);
        let both = head.push(duplicate);
        assert(scopes@ =~= both);
        none.lemma_filter_push(original_scope, included);
        head.lemma_filter_push(duplicate, included);
        let initial = seq![first.0@, first.0@];
        let extended = initial.push(extra.0@);
        assert(scoped_grant_names(scopes@, grants@, provider) =~= initial);
        assert(initial.contains(first.0@));
        assert(!initial.contains(extra.0@)) by {
            assert forall|i: int| 0 <= i < initial.len() implies initial[i] != extra.0@ by { }
        }
        assert(extended[initial.len() as int] == extra.0@);
        extended.lemma_index_contains(initial.len() as int);
        assert(extended.contains(extra.0@));
        assert(extended.len() == 3 && extended[0] == first.0@
            && extended[1] == first.0@ && extended[2] == extra.0@);
        let empty_grants = Seq::<ServiceId>::empty();
        let a = empty_grants.push(scope_grant);
        let ab = a.push(extra_grant);
        let abc = ab.push(extra_duplicate);
        assert(grants@ =~= abc);
        assert(a.drop_last() =~= empty_grants && a.last() == scope_grant);
        assert(ab.drop_last() =~= a && ab.last() == extra_grant);
        assert(abc.drop_last() =~= ab && abc.last() == extra_duplicate);
        reveal_with_fuel(add_remaining_grants, 2);
        assert(add_remaining_grants(initial, a, provider) == initial);
        assert(add_remaining_grants(initial, ab, provider) == extended);
        assert(add_remaining_grants(initial, abc, provider) == extended);
        let mapped = selected@.map_values(|id: ServiceId| id.0@);
        assert(mapped.len() == selected@.len());
        assert forall|i: int| 0 <= i < selected@.len() implies #[trigger] mapped[i] == selected@[i].0@ by { }
    }
    assert(selected@.len() == 3 && selected@[0].0@ == first.0@ && selected@[1].0@ == first.0@ && selected@[2].0@ == extra.0@); // checks profile_grant_integrations_rule with profile_connections_client::check_profile_grant_integrations in profile_snapshot_boundary::profile_grants_keep_scope_order_and_required_routes
}

} // verus!
