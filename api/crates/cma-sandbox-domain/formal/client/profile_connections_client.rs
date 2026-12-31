use cma_sandbox_contract::agent_provider::ModelConnectionServices;
use cma_sandbox_domain::profiles::connection_rules::{append_profile_model_requirement, integration_service_names, provider_service};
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

} // verus!
