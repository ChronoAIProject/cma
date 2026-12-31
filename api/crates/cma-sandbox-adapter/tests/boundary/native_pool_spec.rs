use cma_sandbox_adapter::pool_model_verify::{
    contains, verify, verify_spec, PoolVerificationError,
};
use kube::api::DynamicObject;
use serde_json::{json, Value};

fn object(kind: &str, spec: Value) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.example.test/v1",
        "kind": kind,
        "metadata": {
            "name": "pool",
            "namespace": "fixture",
            "uid": "pool-uid",
            "resourceVersion": "7",
            "labels": {"type": "standard"},
            "annotations": {"policy": "retained"},
        },
        "spec": spec,
    }))
    .unwrap()
}

#[test]
fn pool_verification_requires_exact_owned_identity() {
    let wanted = object("SandboxWarmPool", json!({"replicas": 2}));
    let mut actual = wanted.clone();
    actual
        .metadata
        .labels
        .as_mut()
        .unwrap()
        .insert("added".into(), "default".into());
    assert_eq!(verify(&actual, &wanted), Ok(()));

    let cases: [fn(&mut DynamicObject); 10] = [
        |item| item.metadata.name = Some("neighbor".into()),
        |item| item.metadata.namespace = Some("foreign".into()),
        |item| item.types.as_mut().unwrap().api_version = "agents.example.test/v2".into(),
        |item| item.types = None,
        |item| {
            item.metadata.deletion_timestamp =
                serde_json::from_value(json!("2026-12-31T00:00:00Z")).unwrap()
        },
        |item| {
            item.metadata.owner_references = serde_json::from_value(json!([{
                "apiVersion": "v1", "kind": "Parent", "name": "owner", "uid": "owner-uid",
            }]))
            .unwrap()
        },
        |item| item.metadata.uid = Some(String::new()),
        |item| item.metadata.resource_version = None,
        |item| {
            item.metadata.labels.as_mut().unwrap().remove("type");
        },
        |item| {
            item.metadata
                .annotations
                .as_mut()
                .unwrap()
                .insert("policy".into(), "changed".into());
        },
    ];
    for modify in cases {
        let mut changed = actual.clone();
        modify(&mut changed);
        changed.data["spec"]["replicas"] = json!(3);
        assert_eq!(
            verify(&changed, &wanted),
            Err(PoolVerificationError::Identity)
        );
    }
}

#[test]
fn pool_verification_keeps_network_defaults_and_exact_management() {
    let wanted = object("SandboxTemplate", json!({"replicas": 2}));
    let legacy = object(
        "SandboxTemplate",
        json!({
            "replicas": 2, "networkPolicy": null, "networkPolicyManagement": "Managed",
        }),
    );
    assert_eq!(verify_spec(&legacy, &wanted), Ok(()));
    for spec in [
        json!({"replicas": 2, "networkPolicy": {}}),
        json!({"replicas": 2, "networkPolicyManagement": "Unmanaged"}),
        json!({"replicas": 2, "networkPolicyManagement": null}),
        json!({"replicas": 2, "networkPolicyManagement": true}),
    ] {
        let wrong = object("SandboxTemplate", spec);
        assert_eq!(
            verify_spec(&wrong, &wanted),
            Err(PoolVerificationError::ConfigurationDrift)
        );
    }

    let explicit = object(
        "SandboxTemplate",
        json!({
            "networkPolicy": {"enabled": true}, "networkPolicyManagement": "Unmanaged",
        }),
    );
    assert_eq!(verify_spec(&explicit, &explicit), Ok(()));
    let enriched = object(
        "SandboxTemplate",
        json!({
            "networkPolicy": {"enabled": true, "extra": true},
            "networkPolicyManagement": "Unmanaged",
        }),
    );
    assert_eq!(
        verify_spec(&enriched, &explicit),
        Err(PoolVerificationError::ConfigurationDrift)
    );
    let explicit_management = object(
        "SandboxTemplate",
        json!({"replicas": 2, "networkPolicyManagement": "Unmanaged"}),
    );
    assert_eq!(
        verify_spec(&explicit_management, &explicit_management),
        Ok(())
    );
    assert_eq!(
        verify_spec(&legacy, &explicit_management),
        Err(PoolVerificationError::ConfigurationDrift)
    );
    let explicit_null = object(
        "SandboxTemplate",
        json!({"replicas": 2, "networkPolicy": null}),
    );
    assert_eq!(verify_spec(&explicit_null, &explicit_null), Ok(()));
    assert_eq!(
        verify_spec(&wanted, &explicit_null),
        Err(PoolVerificationError::ConfigurationDrift)
    );
    let claim = object("SandboxClaim", json!({"replicas": 2}));
    let drifted_claim = object("SandboxClaim", json!({"replicas": 1}));
    assert_eq!(
        verify_spec(&drifted_claim, &claim),
        Err(PoolVerificationError::Conflict)
    );
}

#[test]
fn pool_spec_projection_keeps_cardinality_and_context() {
    let wanted = json!({
        "initContainers": [{"resources": {"limits": {"cpu": "1"}, "requests": {"cpu": "1"}}}],
        "containers": [{"readinessProbe": {"periodSeconds": 1, "timeoutSeconds": 5}}],
        "hostPID": false,
        "volumes": [],
    });
    let defaults = json!({
        "initContainers": [{"resources": {"limits": {"cpu": "100m"}, "requests": {"cpu": "1000m"}}}],
        "containers": [{"readinessProbe": {"periodSeconds": 2}}],
    });
    assert!(contains(&defaults, &wanted));

    let mut wrong_request = defaults.clone();
    wrong_request["initContainers"][0]["resources"]["requests"]["cpu"] = json!("100m");
    assert!(!contains(&wrong_request, &wanted));

    let mut extra = defaults.clone();
    extra["containers"].as_array_mut().unwrap().push(json!({}));
    assert!(!contains(&extra, &wanted));
    let mut wrong_timeout = defaults.clone();
    wrong_timeout["containers"][0]["readinessProbe"]["timeoutSeconds"] = json!(2);
    assert!(!contains(&wrong_timeout, &wanted));
    assert!(!contains(&json!({}), &json!({"timeoutSeconds": 5})));
    assert!(!contains(
        &json!({"image": "1000m"}),
        &json!({"image": "1"})
    ));
}
