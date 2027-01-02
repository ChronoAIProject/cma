use cma_pools::canary_policy_fields::{
    canary_policy_authorizes, CanaryLane, CanaryPolicyAuthority, CanaryPolicyKind,
    CanaryPolicyObservation,
};

#[test]
fn canary_lane_and_policy_names_are_exact() {
    assert_eq!(CanaryLane::Agent.name(), "agent");
    assert_eq!(CanaryLane::DebianDesktop.name(), "debian_desktop");
    assert_eq!(CanaryLane::Agent.path(), "runtime_canary_slots.agent");
    assert_eq!(
        CanaryLane::DebianDesktop.path(),
        "runtime_canary_slots.debian_desktop"
    );
    assert_eq!(CanaryPolicyKind::Fresh.id(), "runtime_canary_policy_v1");
    assert_eq!(
        CanaryPolicyKind::Retained.id(),
        "retained_runtime_canary_policy_v1"
    );
}

#[test]
fn canary_policy_authority_requires_each_observed_value() {
    let expected = CanaryPolicyAuthority {
        kind: CanaryPolicyKind::Fresh,
        schema_version: 3,
        revision: 7,
        catalog_sha256: "catalog",
        owner_scope_sha256: "owner",
    };
    let open = CanaryPolicyObservation {
        id: Some("runtime_canary_policy_v1"),
        schema_version: Some(3),
        revision: Some(7),
        open: Some(true),
        catalog_sha256: Some("catalog"),
        owner_scope_sha256: Some("owner"),
    };
    assert!(canary_policy_authorizes(&expected, &open));
    for bad in [
        CanaryPolicyObservation {
            id: Some("retained_runtime_canary_policy_v1"),
            ..open
        },
        CanaryPolicyObservation {
            schema_version: None,
            ..open
        },
        CanaryPolicyObservation {
            revision: Some(8),
            ..open
        },
        CanaryPolicyObservation {
            open: Some(false),
            ..open
        },
        CanaryPolicyObservation {
            catalog_sha256: Some("owner"),
            ..open
        },
        CanaryPolicyObservation {
            owner_scope_sha256: None,
            ..open
        },
    ] {
        assert!(!canary_policy_authorizes(&expected, &bad));
    }
}

#[test]
fn prepared_target_ids_are_distinct() {
    use cma_pools::{prepared_target_document_id, warm_pool::WarmPoolLane};

    assert_eq!(prepared_target_document_id(WarmPoolLane::Agent), "target");
    assert_eq!(
        prepared_target_document_id(WarmPoolLane::Machine),
        "machine-target"
    );
}
