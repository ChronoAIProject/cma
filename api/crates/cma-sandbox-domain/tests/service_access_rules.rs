use cma_sandbox_domain::credential::SandboxCredentialAuthority;
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox::service_access::{
    additive_service_name_valid, cold_service_access_settled, live_delivery_authority_matches,
    live_service_delivery_runtime_matches, revive_credential_generation_allowed, revive_service_access_authority_matches,
    route_live_service_delivery, route_scoped_live_service_delivery, scope_service_ids_valid, scope_service_name_valid,
    service_access_request_time_valid, service_access_rotation_required,
    stored_service_grant_header_valid, LiveServiceDelivery, StoredServiceGrantHeader,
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

#[test]
fn live_delivery_keeps_exact_receipt_and_previous_key() {
    use LiveServiceDelivery::{Install, Refuse, Replay};

    let delivered = SandboxCredentialAuthority {
        generation: 7,
        provider_key_id: "new-provider-id".into(),
        provider_state_version: 1,
        issued_at: "2026-01-01T00:00:00Z".into(),
        expires_at: "2026-01-02T00:00:00Z".into(),
        grant_fingerprint: "a".repeat(64),
    };
    let previous = SandboxCredentialAuthority {
        provider_key_id: "old-provider-id".into(),
        ..delivered.clone()
    };
    let changes: [fn(&mut SandboxCredentialAuthority); 6] = [
        |value| value.generation += 1,
        |value| value.provider_key_id.push('x'),
        |value| value.provider_state_version += 1,
        |value| value.issued_at.push('x'),
        |value| value.expires_at.push('x'),
        |value| value.grant_fingerprint.push('x'),
    ];

    assert!(live_delivery_authority_matches(&delivered, &delivered));
    for change in changes {
        let mut wrong = delivered.clone();
        change(&mut wrong);
        assert!(!live_delivery_authority_matches(&wrong, &delivered));
        assert!(matches!(
            route_live_service_delivery(Some(&previous), Some(&wrong), &delivered),
            Refuse
        ));
    }
    assert!(matches!(
        route_live_service_delivery(Some(&delivered), None, &delivered),
        Replay
    ));
    assert!(matches!(
        route_live_service_delivery(Some(&delivered), Some(&delivered), &delivered),
        Refuse
    ));
    assert!(matches!(
        route_live_service_delivery(None, Some(&delivered), &delivered),
        Refuse
    ));
    let result = route_live_service_delivery(Some(&previous), Some(&delivered), &delivered);
    let Install {
        previous: original_key,
    } = result
    else {
        panic!("expected the previous authority to remain available for revocation");
    };
    assert!(std::ptr::eq(original_key, &previous));
}

#[test]
fn live_delivery_requires_exact_effective_fingerprint() {
    let delivered = SandboxCredentialAuthority {
        generation: 2,
        provider_key_id: "new".into(),
        provider_state_version: 1,
        issued_at: "2026-01-01T00:00:00Z".into(),
        expires_at: "2026-01-02T00:00:00Z".into(),
        grant_fingerprint: "effective".into(),
    };
    let previous = SandboxCredentialAuthority {
        generation: 1,
        provider_key_id: "old".into(),
        ..delivered.clone()
    };
    for mismatched in ["", "other", "Effective", "effective "] {
        assert!(matches!(
            route_scoped_live_service_delivery(mismatched, Some(&delivered), None, &delivered),
            LiveServiceDelivery::Refuse
        ));
        assert!(matches!(
            route_scoped_live_service_delivery(mismatched, Some(&previous), Some(&delivered), &delivered),
            LiveServiceDelivery::Refuse
        ));
    }
    assert!(matches!(
        route_scoped_live_service_delivery("effective", Some(&delivered), None, &delivered),
        LiveServiceDelivery::Replay
    ));
    assert!(matches!(
        route_scoped_live_service_delivery("effective", Some(&previous), Some(&delivered), &delivered),
        LiveServiceDelivery::Install { previous: selected } if std::ptr::eq(selected, &previous)
    ));
    assert!(matches!(
        route_scoped_live_service_delivery("effective", None, Some(&delivered), &delivered),
        LiveServiceDelivery::Refuse
    ));
}

#[test]
fn revive_generation_requires_an_empty_pending_slot_and_a_checked_successor() {
    assert!(revive_credential_generation_allowed(7, Some(7), false, 8, 9));
    assert!(revive_credential_generation_allowed(7, None, false, 8, 9));
    assert!(!revive_credential_generation_allowed(0, None, false, 8, 9));
    assert!(!revive_credential_generation_allowed(7, Some(8), false, 8, 9));
    assert!(!revive_credential_generation_allowed(7, Some(7), true, 8, 9));
    assert!(!revive_credential_generation_allowed(7, Some(7), false, 8, 8));
    assert!(!revive_credential_generation_allowed(7, Some(7), false, 8, 10));
    assert!(revive_credential_generation_allowed(7, None, false, u64::MAX - 1, u64::MAX));
    assert!(!revive_credential_generation_allowed(7, None, false, u64::MAX, 0));
}

#[test]
fn live_delivery_checks_exact_runtime_before_custody() {
    use SandboxStatus::{Active, Paused};

    let runtime = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "runtime-id".into(),
        runtime_version: "runtime-version".into(),
        provision_generation: Some(1),
        bound_at: "2026-01-01T00:00:00Z".into(),
    };
    assert!(live_service_delivery_runtime_matches(
        Active,
        Some(&runtime),
        &runtime,
        7,
        7
    ));
    assert!(!live_service_delivery_runtime_matches(
        Paused,
        Some(&runtime),
        &runtime,
        7,
        7
    ));
    assert!(!live_service_delivery_runtime_matches(
        Active, None, &runtime, 7, 7
    ));
    assert!(!live_service_delivery_runtime_matches(
        Active,
        Some(&runtime),
        &runtime,
        7,
        8
    ));

    let edits: [fn(&mut RuntimeBinding); 5] = [
        |binding| binding.boot_id = None,
        |binding| binding.runtime_id.push('x'),
        |binding| binding.runtime_version.push('x'),
        |binding| binding.provision_generation = Some(2),
        |binding| binding.bound_at.push('x'),
    ];
    for edit in edits {
        let mut changed = runtime.clone();
        edit(&mut changed);
        assert!(!live_service_delivery_runtime_matches(
            Active,
            Some(&runtime),
            &changed,
            7,
            7
        ));
    }
    let mut invalid = runtime;
    for generation in [None, Some(0)] {
        invalid.provision_generation = generation;
        assert!(!live_service_delivery_runtime_matches(
            Active,
            Some(&invalid),
            &invalid,
            7,
            7
        ));
    }
}

#[test]
fn revive_credential_checks_current_fence_and_runtime() {
    let runtime = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "runtime-id".into(),
        runtime_version: "runtime-version".into(),
        provision_generation: Some(4),
        bound_at: "2026-01-01T00:00:00Z".into(),
    };
    let mut lease = ActiveOpLease::successor(
        None,
        "operation".into(),
        MajorOpKind::ReviveSandbox,
        "holder".into(),
        10,
    )
    .unwrap();
    let fence = lease.op_fence;
    assert!(revive_service_access_authority_matches(
        Some(&runtime),
        4,
        Some(lease.observe()),
        "holder",
        fence
    ));
    assert!(!revive_service_access_authority_matches(
        Some(&runtime),
        4,
        Some(lease.observe()),
        "other",
        fence
    ));
    assert!(!revive_service_access_authority_matches(
        Some(&runtime),
        4,
        Some(lease.observe()),
        "holder",
        fence + 1
    ));
    assert!(!revive_service_access_authority_matches(
        Some(&runtime),
        3,
        Some(lease.observe()),
        "holder",
        fence
    ));
    assert!(!revive_service_access_authority_matches(
        None,
        4,
        Some(lease.observe()),
        "holder",
        fence
    ));
    assert!(!revive_service_access_authority_matches(
        Some(&runtime),
        4,
        None,
        "holder",
        fence
    ));
    lease.phase = OpExecPhase::FencingRollback;
    assert!(!revive_service_access_authority_matches(
        Some(&runtime),
        4,
        Some(lease.observe()),
        "holder",
        fence
    ));
    lease.phase = OpExecPhase::Executing;
    lease.op_kind = MajorOpKind::PauseSandbox;
    assert!(!revive_service_access_authority_matches(
        Some(&runtime),
        4,
        Some(lease.observe()),
        "holder",
        fence
    ));
}
