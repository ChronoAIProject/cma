use cma_sandbox_domain::sandbox::service_access::{
    additive_service_name_valid, cold_service_access_settled, scope_service_ids_valid,
    scope_service_name_valid, service_access_request_time_valid, service_access_rotation_required,
    stored_service_grant_header_valid, StoredServiceGrantHeader,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::ServiceId;

#[test]
fn service_access_boundaries() {
    use SandboxStatus::{Active, Paused};

    assert!(cold_service_access_settled(Paused, false, false, false));
    assert!(!cold_service_access_settled(Active, false, false, false));
    assert!(!cold_service_access_settled(Paused, true, false, false));
    assert!(!cold_service_access_settled(Paused, false, true, false));
    assert!(!cold_service_access_settled(Paused, false, false, true));

    assert!(!service_access_rotation_required(0, None));
    assert!(!service_access_rotation_required(0, Some(0)));
    assert!(service_access_rotation_required(7, None));
    assert!(service_access_rotation_required(7, Some(6)));
    assert!(service_access_rotation_required(7, Some(7)));
    assert!(!service_access_rotation_required(7, Some(8)));
    assert!(service_access_rotation_required(u64::MAX, Some(u64::MAX)));

    let exact_bytes = "é".repeat(128);
    assert!(additive_service_name_valid(&exact_bytes));
    assert!(!additive_service_name_valid(&(exact_bytes + "x")));
    assert!(additive_service_name_valid("catalog entry"));
    assert!(!additive_service_name_valid(""));
    assert!(!additive_service_name_valid("\u{2003}catalog"));
    assert!(!additive_service_name_valid("catalog\u{00a0}"));
    assert!(!additive_service_name_valid("catalog\u{0085}entry"));
}

#[test]
fn live_scope_service_boundaries() {
    let longest_name = "a".repeat(128);
    assert!(scope_service_name_valid(&longest_name));
    assert!(!scope_service_name_valid(&(longest_name + "x")));
    for value in ["", "space name", "/", "é"] {
        assert!(!scope_service_name_valid(value));
    }
    assert!(scope_service_name_valid("A-9_z"));

    let service = ServiceId::new("A-9_z");
    let mut services = vec![service; 32];
    assert!(scope_service_ids_valid(&services));
    services.push(ServiceId::new("more"));
    assert!(!scope_service_ids_valid(&services));
    assert!(!scope_service_ids_valid(&[]));
    services.truncate(32);
    services[31] = ServiceId::new("A/9");
    assert!(!scope_service_ids_valid(&services));
}

#[test]
fn grant_owner_time_and_generation() {
    let grant = StoredServiceGrantHeader {
        owner: "owner",
        author: "owner",
        previous_time: 10,
        issued_time: 10,
        updated_time: 11,
        previous_floor: 2,
        floor: 3,
        reserved: 3,
    };
    assert!(stored_service_grant_header_valid(grant));
    assert!(stored_service_grant_header_valid(
        StoredServiceGrantHeader {
            issued_time: 11,
            ..grant
        }
    ));
    for invalid_grant in [
        StoredServiceGrantHeader {
            author: "other",
            ..grant
        },
        StoredServiceGrantHeader {
            issued_time: 9,
            ..grant
        },
        StoredServiceGrantHeader {
            issued_time: 12,
            ..grant
        },
        StoredServiceGrantHeader { floor: 2, ..grant },
        StoredServiceGrantHeader { floor: 4, ..grant },
    ] {
        assert!(!stored_service_grant_header_valid(invalid_grant));
    }
    assert!(service_access_request_time_valid(Some(11), Some(10)));
    assert!(service_access_request_time_valid(Some(10), Some(10)));
    assert!(!service_access_request_time_valid(Some(9), Some(10)));
    assert!(!service_access_request_time_valid(None, Some(10)));
    assert!(!service_access_request_time_valid(Some(10), None));
}
