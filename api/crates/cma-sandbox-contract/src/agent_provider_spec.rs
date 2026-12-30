verus! {

pub open spec fn connection_service_matches(
    services: ModelConnectionServices,
    service: &str,
    matches: bool,
) -> bool {
    matches == (service@ == services.managed@
        || service@ == services.legacy_managed@
        || service@ == services.subscription@)
}

}
