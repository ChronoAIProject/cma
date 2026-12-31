verus! {

pub open spec fn provider_service(provider: ModelConnectionServices, label: Seq<char>) -> bool {
    label == provider.managed@ || label == provider.legacy_managed@ || label == provider.subscription@
}

pub open spec fn integration_service_projection(
    scopes: &[ServiceId], provider: ModelConnectionServices, selected: Seq<&ServiceId>,
) -> bool {
    selected.map_values(|id: &ServiceId| *id)
        == scopes@.filter(|service: ServiceId| !provider_service(provider, service.0@))
}


pub open spec fn profile_model_requirement_added(
    before: Seq<ServiceId>, access: ModelAccess, provider: ModelConnectionServices,
    after: Seq<ServiceId>,
) -> bool {
    &&& after.len() == before.len() + 1
    &&& after.take(before.len() as int) =~= before
    &&& after.last().0@ == if access is ChronoaiManaged { provider.managed@ } else { provider.subscription@ }
}


pub open spec fn profile_has_service_rule(grants: Seq<ServiceId>, service: &str, found: bool) -> bool {
    found == service_in(grants, service@)
}

pub open spec fn profile_grant_model_requirement_added(
    before: Seq<ServiceId>, access: ModelAccess, provider: ModelConnectionServices,
    grants: Seq<ServiceId>, after: Seq<ServiceId>,
) -> bool {
    &&& after.len() == before.len() + 1
    &&& after.take(before.len() as int) =~= before
    &&& after.last().0@ == if access is OwnCredentials {
        provider.subscription@
    } else if profile_has_service_rule(grants, provider.legacy_managed, true)
        && !profile_has_service_rule(grants, provider.managed, true) {
        provider.legacy_managed@
    } else {
        provider.managed@
    }
}

pub open spec fn service_in(grants: Seq<ServiceId>, text: Seq<char>) -> bool {
    exists |i: int| 0 <= i < grants.len() && (#[trigger] grants[i]).0@ == text
}

pub open spec fn scoped_grant_names(
    scopes: Seq<ServiceId>, grants: Seq<ServiceId>, provider: ModelConnectionServices,
) -> Seq<Seq<char>> {
    scopes.filter(|row: ServiceId| !provider_service(provider, row.0@)
        && service_in(grants, row.0@)).map_values(|row: ServiceId| row.0@)
}

pub open spec fn add_remaining_grants(
    initial: Seq<Seq<char>>, grants: Seq<ServiceId>, provider: ModelConnectionServices,
) -> Seq<Seq<char>>
    decreases grants.len(),
{
    if grants.len() == 0 {
        initial
    } else {
        let before = add_remaining_grants(initial, grants.drop_last(), provider);
        let added = grants.last().0@;
        if provider_service(provider, added) || before.contains(added) {
            before
        } else {
            before.push(added)
        }
    }
}

pub open spec fn profile_grant_integrations_rule(
    scopes: Seq<ServiceId>, grants: Seq<ServiceId>, provider: ModelConnectionServices,
    selected: Seq<ServiceId>,
) -> bool {
    selected.map_values(|row: ServiceId| row.0@)
        == add_remaining_grants(scoped_grant_names(scopes, grants, provider), grants, provider)
}

proof fn service_projection_membership(services: Seq<ServiceId>, text: Seq<char>)
    ensures service_in(services, text) == services.map_values(|row: ServiceId| row.0@).contains(text)
{
    let mapped = services.map_values(|row: ServiceId| row.0@);
    if service_in(services, text) {
        let i = choose|i: int| 0 <= i < services.len() && (#[trigger] services[i]).0@ == text;
        assert(mapped[i] == text);
        mapped.lemma_index_contains(i);
    }
    if mapped.contains(text) {
        let i = mapped.lemma_contains_to_index(text);
        assert(services[i].0@ == text);
    }
}


pub open spec fn integration_names(scopes: Seq<ServiceId>, provider: ModelConnectionServices) -> Seq<Seq<char>> {
    scopes.filter(|service: ServiceId| !provider_service(provider, service.0@))
        .map_values(|service: ServiceId| service.0@)
}

pub open spec fn profile_integration_names_appended(
    scopes: Seq<ServiceId>, provider: ModelConnectionServices, before: Seq<&str>, after: Seq<&str>,
) -> bool {
    after.map_values(|name: &str| name@)
        =~= before.map_values(|name: &str| name@) + integration_names(scopes, provider)
}

pub open spec fn profile_credential_candidates_rule(
    scopes: Seq<ServiceId>, baseline: Seq<ServiceId>, access: ModelAccess,
    provider: ModelConnectionServices, names: Seq<&str>,
) -> bool {
    let allowed = integration_names(scopes, provider) + integration_names(baseline, provider);
    names.map_values(|name: &str| name@) =~= if access is ChronoaiManaged {
        allowed.push(provider.managed@)
    } else {
        allowed
    }
}

} // verus!
