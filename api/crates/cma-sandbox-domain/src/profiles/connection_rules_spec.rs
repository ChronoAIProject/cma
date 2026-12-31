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

} // verus!
