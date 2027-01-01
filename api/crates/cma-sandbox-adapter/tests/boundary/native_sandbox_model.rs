use cma_sandbox_adapter::{
    pods::{name_hash, TRACKING_LABEL},
    sandbox_model::{
        owned_sandbox_pod, sandbox_ready, sandbox_spec_annotation_matches, sandbox_spec_digest,
        SPEC_ANNOTATION,
    },
};
use k8s_openapi::api::core::v1::Pod;
use kube::api::DynamicObject;
use serde_json::{json, Value};

fn sandbox(generation: Option<i64>, conditions: Value) -> DynamicObject {
    serde_json::from_value(json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "metadata": {"name": "fixture", "generation": generation},
        "status": {"conditions": conditions},
    }))
    .unwrap()
}

#[test]
fn sandbox_ready_requires_a_current_ready_condition() {
    let ready = json!({"type": "Ready", "status": "True", "observedGeneration": 9});
    let stale = json!({"type": "Ready", "status": "True", "observedGeneration": 8});
    let missing = json!({"type": "Ready", "status": "True"});
    let false_status = json!({"type": "Ready", "status": "False", "observedGeneration": 9});
    let wrong_kind = json!({"type": "Scheduled", "status": "True", "observedGeneration": 9});
    let malformed = json!({"type": "Ready", "status": true, "observedGeneration": "9"});
    for conditions in [
        Value::Null,
        json!({}),
        json!([]),
        json!([stale, missing, false_status, wrong_kind, malformed]),
    ] {
        assert!(!sandbox_ready(&sandbox(Some(9), conditions)));
    }
    assert!(sandbox_ready(&sandbox(Some(9), json!([stale, ready]))));
    assert!(sandbox_ready(&sandbox(Some(9), json!([ready, stale]))));
    assert!(!sandbox_ready(&sandbox(None, json!([ready]))));
    assert!(!sandbox_ready(&sandbox(
        Some(0),
        json!([{"type": "Ready", "status": "True", "observedGeneration": 0}]),
    )));
}

#[test]
fn sandbox_ownership_checks_the_full_controller_reference() {
    let owner = json!({
        "apiVersion": "agents.x-k8s.io/v1beta1",
        "kind": "Sandbox",
        "name": "fixture",
        "uid": "current",
        "controller": true,
    });
    let pod_with_owner = |owners| {
        json!({
            "metadata": {
                "name": "pod",
                "namespace": "fixture",
                "labels": {"cma/control-plane": "fixture", TRACKING_LABEL: name_hash("fixture")},
                "ownerReferences": owners,
            },
        })
    };
    let checks = |value| {
        let pod: Pod = serde_json::from_value(value).unwrap();
        owned_sandbox_pod(&pod, "fixture", "fixture", "fixture", "current")
    };
    let mut stale = owner.clone();
    stale["uid"] = json!("old");
    assert!(checks(pod_with_owner(json!([stale, owner]))));
    assert!(checks(pod_with_owner(json!([owner, stale]))));
    for (field, wrong) in [
        ("apiVersion", json!("agents.x-k8s.io/v1alpha1")),
        ("kind", json!("Pod")),
        ("name", json!("other")),
        ("uid", json!("old")),
        ("controller", json!(false)),
    ] {
        let mut wrong_owner = owner.clone();
        wrong_owner[field] = wrong;
        assert!(!checks(pod_with_owner(json!([wrong_owner]))), "{field}");
    }
    assert!(!checks(pod_with_owner(json!([]))));
    for path in [
        "/metadata/namespace",
        "/metadata/labels/cma~1control-plane",
        "/metadata/labels/agents.x-k8s.io~1sandbox-name-hash",
    ] {
        let mut pod = pod_with_owner(json!([owner]));
        *pod.pointer_mut(path).unwrap() = json!("other");
        assert!(!checks(pod), "{path}");
    }
}

#[test]
fn native_sandbox_probe_compatibility_requires_the_exact_recreated_spec() {
    let current_spec = json!({
        "operatingMode": "Running",
        "podTemplate": {"spec": {"containers": [{
            "name": "runtime",
            "readinessProbe": {"periodSeconds": 1, "timeoutSeconds": 5},
        }]}},
    });
    let with_digest = |spec: Value, annotation: Option<String>| {
        let mut object = sandbox(Some(9), Value::Null);
        object.data["spec"] = spec;
        if let Some(annotation) = annotation {
            object
                .metadata
                .annotations
                .get_or_insert_with(Default::default)
                .insert(SPEC_ANNOTATION.to_owned(), annotation);
        }
        object
    };
    let desired = with_digest(
        current_spec.clone(),
        Some(sandbox_spec_digest(&current_spec).unwrap()),
    );
    assert!(sandbox_spec_annotation_matches(&desired, &desired).unwrap());
    let probe_path = "/podTemplate/spec/containers/0/readinessProbe";
    for (period, timeout) in [(true, false), (false, true), (true, true)] {
        let mut old = current_spec.clone();
        let probe = old.pointer_mut(probe_path).unwrap();
        if period {
            probe["periodSeconds"] = json!(2);
        }
        if timeout {
            probe
                .as_object_mut()
                .unwrap()
                .shift_remove("timeoutSeconds");
        }
        let old_digest = sandbox_spec_digest(&old).unwrap();
        assert!(sandbox_spec_annotation_matches(
            &with_digest(old.clone(), Some(old_digest.clone())),
            &desired
        )
        .unwrap());
        if !period {
            old.pointer_mut(probe_path).unwrap()["timeoutSeconds"] = Value::Null;
            assert!(!sandbox_spec_annotation_matches(
                &with_digest(old, Some(old_digest)),
                &desired
            )
            .unwrap());
        } else {
            old["podTemplate"]["spec"]["containers"][0]["name"] = json!("other");
            let other_digest = sandbox_spec_digest(&old).unwrap();
            assert!(!sandbox_spec_annotation_matches(
                &with_digest(old, Some(other_digest)),
                &desired
            )
            .unwrap());
        }
    }
    let missing = with_digest(current_spec, None);
    assert!(sandbox_spec_annotation_matches(&missing, &missing).unwrap());
    assert!(!sandbox_spec_annotation_matches(&missing, &desired).unwrap());
}
