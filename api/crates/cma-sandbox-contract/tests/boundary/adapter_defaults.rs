use cma_sandbox_contract::adapter::default_rules::{
    inspection_route, provision_route, retained_context_admitted, InspectionRoute, ProvisionRoute,
};

#[test]
fn provision_only_dispatches_the_unfunded_initial_generation() {
    for generation in [0, 1, 2, u64::MAX] {
        assert_eq!(provision_route(true, generation), ProvisionRoute::Funded);
    }
    assert_eq!(provision_route(false, 0), ProvisionRoute::MissingGeneration);
    assert_eq!(provision_route(false, 1), ProvisionRoute::InitialGeneration);
    assert_eq!(provision_route(false, 2), ProvisionRoute::LaterGeneration);
}

#[test]
fn retained_context_needs_an_operation_sequence() {
    assert!(!retained_context_admitted(0));
    assert!(retained_context_admitted(1));
    assert!(retained_context_admitted(u64::MAX));
}

#[test]
fn inspection_refuses_before_consulting_status() {
    let exact = ("sandbox", 5);
    for (handle, scope, state) in [
        ("other", exact, b"running".as_slice()),
        ("handle", ("other", 5), b"running".as_slice()),
        ("handle", ("sandbox", 6), b"running".as_slice()),
        ("handle", exact, b"stopped".as_slice()),
    ] {
        for has_home in [false, true] {
            assert_eq!(
                inspection_route("handle", exact, handle, scope, state, has_home),
                InspectionRoute::Refuse,
            );
        }
    }
    assert_eq!(
        inspection_route("handle", exact, "handle", exact, b"rUnNiNg", true),
        InspectionRoute::ReadStatus,
    );
    assert_eq!(
        inspection_route("handle", exact, "handle", exact, b"running", false),
        InspectionRoute::Observation,
    );
}
