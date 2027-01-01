use cma_sandbox_adapter::runtime_route_policy::*;

#[test]
fn provider_routes_keep_original_authority_and_read_order() {
    assert!(native_runtime_handle(b"agent-sandbox:real"));
    assert!(!native_runtime_handle(b"agent-sandbox"));
    assert_eq!(batch_provider_routes(&[b"legacy", b"legacy2", b"agent-sandbox:one"]), (true, true));
    assert_eq!(batch_provider_routes(&[]), (false, false));
    assert_eq!(binding_headroom(5, 2), 2);
    assert_eq!(native_assignment_headroom(1024, 0), 1024);
    assert_eq!(native_assignment_headroom(1024, 1023), 1);
    assert_eq!(native_assignment_headroom(1024, 1024), 0);
    assert_eq!(native_assignment_headroom(1024, 1025), 0);
    assert_eq!(home_route(true, false, false, None), HomeRoute::ObserveLegacy);
    assert_eq!(home_route(true, false, true, Some(true)), HomeRoute::Refused);
    assert_eq!(home_route(true, false, false, Some(true)), HomeRoute::Allowed);
    assert_eq!(journaled_create_route(true, None), CreateRoute::ObserveJournalSupport);
    assert_eq!(journaled_create_route(false, None), CreateRoute::Allowed);
    assert_eq!(journaled_create_route(true, Some(false)), CreateRoute::Refused);
    assert!(matches!(funding_route(Some(0), Some(&7u64)), FundingRoute::Existing(7)));
    assert!(matches!(funding_route(None, Some(&7u64)), FundingRoute::NoDeadline));
    assert!(matches!(provider_existence::<u64>(true, None), ProviderExistence::Pending));
    assert_eq!(runtime_existence::<u64>(ProviderExistence::Observed(&Ok(true)), ProviderExistence::Pending), ExistencePlan::Found);
    assert_eq!(runtime_existence(ProviderExistence::Observed(&Err(1)), ProviderExistence::Observed(&Err(2))), ExistencePlan::ReturnLegacyError);
    assert_eq!(runtime_existence(ProviderExistence::Observed(&Err(1)), ProviderExistence::Observed(&Ok(false))), ExistencePlan::ReturnNativeError);
}

#[test]
fn configured_provider_keeps_the_persisted_route() {
    assert_eq!(configured_provider(true, Some("legacy"), None), None);
    assert_eq!(configured_provider(false, None, Some("native")), None);
    assert_eq!(configured_provider(true, Some("legacy"), Some("native")), Some("native"));
    assert_eq!(configured_provider(false, Some("legacy"), Some("native")), Some("legacy"));
}
