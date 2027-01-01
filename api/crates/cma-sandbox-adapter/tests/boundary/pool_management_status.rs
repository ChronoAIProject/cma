use cma_sandbox_adapter::{management_status::*, management_status_policy::*};
use kube::api::DynamicObject;
use serde_json::{json, Value};

fn pool(spec: Value, generation: Option<i64>, status: Value) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1alpha1",
        "kind": "SandboxWarmPool",
        "metadata": {"name": "original", "generation": generation},
        "spec": spec,
        "status": status,
    }))
    .unwrap()
}

#[test]
fn pool_target_reads_only_a_bounded_unsigned_replica_count() {
    for (value, target) in [(0, Some(0)), (1, Some(1)), (1000, Some(1000)), (1001, None)] {
        assert_eq!(
            native_pool_target(&pool(json!({"replicas": value}), None, json!({}))),
            target
        );
    }
    assert_eq!(native_pool_target(&pool(json!({}), None, json!({}))), None);
    for value in [
        json!(null),
        json!(false),
        json!("1"),
        json!(-1),
        json!(1.0),
        json!([]),
        json!({}),
    ] {
        assert_eq!(
            native_pool_target(&pool(json!({"replicas": value}), None, json!({}))),
            None
        );
    }
}

#[test]
fn pool_ready_ignores_stale_generation_and_refuses_invalid_fresh_counts() {
    for (generation, observed) in [
        (None, json!(7)),
        (Some(7), json!(6)),
        (Some(0), json!(0)),
        (Some(7), json!("7")),
        (Some(7), json!(null)),
    ] {
        let object = pool(
            json!({}),
            generation,
            json!({"observedGeneration": observed, "readyReplicas": null}),
        );
        assert_eq!(native_pool_ready(&object), (false, Some(0)));
    }
    let missing = pool(json!({}), Some(7), json!({"observedGeneration": 7}));
    assert_eq!(native_pool_ready(&missing), (true, Some(0)));
    for (value, ready) in [
        (json!(7), Some(7)),
        (json!(10_000), Some(10_000)),
        (json!(10_001), None),
        (json!(null), None),
        (json!(false), None),
        (json!("7"), None),
        (json!(-1), None),
        (json!(7.0), None),
        (json!([]), None),
        (json!({}), None),
    ] {
        let current = pool(
            json!({}),
            Some(7),
            json!({"observedGeneration": 7, "readyReplicas": value}),
        );
        assert_eq!(native_pool_ready(&current), (true, ready));
    }
}

#[test]
fn pool_canary_target_requires_zero_only_for_canaries() {
    assert!(native_pool_canary_target_allowed(false, 1));
    assert!(native_pool_canary_target_allowed(false, 0));
    assert!(native_pool_canary_target_allowed(true, 0));
    assert!(!native_pool_canary_target_allowed(true, 1));
}

#[test]
fn recorded_pool_status_keeps_its_shape_and_original_spare_boundary() {
    for (observed, desired, ready, has_spare) in [
        (true, 1, 1, true),
        (false, 1, 1, false),
        (true, 0, 1, false),
        (true, 1, 0, false),
    ] {
        let expected = json!({
            "binding": {"name":"retained-pool"},
            "observed": observed,
            "desired_replicas": desired,
            "ready_replicas": ready,
        });
        let status: NativePoolStatus<Value> = serde_json::from_value(expected.clone()).unwrap();
        assert_eq!(status.has_ready_spare(), has_spare);
        assert_eq!(serde_json::to_value(status).unwrap(), expected);
    }
}
