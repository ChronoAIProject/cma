use layer2_core::sandbox::{
    SandboxHome, observe_prepared_home, same_native_home_pool, same_prepared_home,
};
use serde_json::{Value, json};

fn recorded_request() -> Value {
    let policy = json!({
        "mode": "native_vct_full_home_v2",
        "storage_class": "storage",
        "capacity_gib": 64
    });
    json!({
        "pool": {
            "spec": {
                "cold_canary": true,
                "generation": 3,
                "image": {"uri": "runtime", "labels": {"test": "blue"}},
                "cpu_millis": 1000,
                "memory_mib": 2048,
                "home": policy
            },
            "pod_policy": {
                "runtime_class": "runtime",
                "service_account": "service",
                "image_pull_secrets": ["secret-a", "secret-b"],
                "template_network_policy": {
                    "ingress": [{"ports": [{"protocol": "TCP", "port": 8000}]}],
                    "egress": [{"to": [{"ipBlock": {"cidr": "10.0.0.0/8"}}]}]
                },
                "fs_group_change_policy": "OnRootMismatch"
            },
            "name": "pool",
            "uid": "pool-uid",
            "template_name": "template",
            "template_uid": "template-uid",
            "config_sha256": "a".repeat(64)
        },
        "home": {
            "volume_id": "volume",
            "sandbox_id": "sandbox",
            "policy": policy,
            "scope": "b".repeat(64)
        },
        "runtime_generation": 11
    })
}

fn recorded_home() -> Value {
    let request = recorded_request();
    let claim = json!({
        "request": request,
        "name": "claim",
        "uid": "claim-uid",
        "resource_version": "17",
        "sandbox_name": "member"
    });
    json!({
        "request": request["home"],
        "receipt": {
            "native_authority": {
                "claim": claim,
                "sandbox_uid": "member-uid",
                "pvc_uid": "pvc-uid"
            },
            "volume_id": "volume",
            "request_sha256": "c".repeat(64),
            "storage_reference": "home-member",
            "storage_generation": "pvc-uid"
        },
        "released": false,
        "native_pool": {
            "request": request,
            "claim": claim,
            "cleanup": {
                "request": request,
                "claim": claim,
                "members": [
                    {"name": "member", "uid": "member-uid", "pvc_uid": "pvc-uid"},
                    {"name": "second", "uid": "second-uid"}
                ]
            },
            "cleaned": false
        }
    })
}

fn assert_home_comparison(original: &SandboxHome, candidate: &SandboxHome) {
    let equal = original == candidate;
    assert_eq!(same_prepared_home(Some(original), Some(candidate)), equal);
    assert_eq!(same_prepared_home(Some(candidate), Some(original)), equal);
}

#[test]
fn optional_home_keeps_all_attached_custody() {
    let value = recorded_home();
    let original: SandboxHome = serde_json::from_value(value.clone()).unwrap();
    let encoded = serde_json::to_vec(&original).unwrap();
    let restored = serde_json::from_slice(&encoded).unwrap();
    assert_home_comparison(&original, &restored);
    assert!(same_prepared_home(None, None));
    assert!(!same_prepared_home(None, Some(&original)));
    assert!(!same_prepared_home(Some(&original), None));

    for (path, replacement) in [
        ("/released", json!(true)),
        ("/request/volume_id", json!("other-volume")),
        ("/request/sandbox_id", json!("other-sandbox")),
        ("/request/policy/capacity_gib", json!(65)),
        ("/request/scope", Value::Null),
        ("/receipt", Value::Null),
        ("/receipt/volume_id", json!("other-volume")),
        ("/receipt/request_sha256", json!("d".repeat(64))),
        ("/receipt/storage_reference", json!("home-other")),
        ("/receipt/storage_generation", json!("other-generation")),
        ("/receipt/native_authority", Value::Null),
        (
            "/receipt/native_authority/claim/resource_version",
            json!("18"),
        ),
        (
            "/receipt/native_authority/claim/request/runtime_generation",
            json!(12),
        ),
        (
            "/receipt/native_authority/sandbox_uid",
            json!("other-member-uid"),
        ),
        ("/receipt/native_authority/pvc_uid", json!("other-pvc-uid")),
        ("/native_pool", Value::Null),
    ] {
        let mut candidate = value.clone();
        *candidate.pointer_mut(path).unwrap() = replacement;
        let candidate = serde_json::from_value(candidate).unwrap();
        assert_ne!(original, candidate, "{path}");
        assert_home_comparison(&original, &candidate);
    }
}

#[test]
fn native_pool_preserves_the_complete_reservation() {
    let value = recorded_home();
    let original: SandboxHome = serde_json::from_value(value.clone()).unwrap();
    let observed = observe_prepared_home(Some(&original)).unwrap();
    let pool = observed.native_pool.as_ref().unwrap();
    assert!(same_native_home_pool(pool, pool));

    for (path, replacement) in [
        ("/native_pool/cleaned", json!(true)),
        ("/native_pool/claim", Value::Null),
        ("/native_pool/claim/name", json!("another-claim")),
        ("/native_pool/claim/uid", json!("another-claim-uid")),
        ("/native_pool/claim/sandbox_name", Value::Null),
        ("/native_pool/claim/resource_version", json!("18")),
        ("/native_pool/claim/request/runtime_generation", json!(12)),
        ("/native_pool/request/runtime_generation", json!(12)),
        ("/native_pool/request/pool/spec/generation", json!(4)),
        (
            "/native_pool/request/pool/spec/image/labels/test",
            json!("red"),
        ),
        (
            "/native_pool/request/pool/pod_policy/image_pull_secrets",
            json!(["secret-b", "secret-a"]),
        ),
        (
            "/native_pool/request/pool/pod_policy/template_network_policy/ingress/0/ports/0/port",
            json!(8001),
        ),
        ("/native_pool/cleanup", Value::Null),
        ("/native_pool/cleanup/request/runtime_generation", json!(12)),
        ("/native_pool/cleanup/claim", Value::Null),
        ("/native_pool/cleanup/claim/resource_version", json!("18")),
        ("/native_pool/cleanup/members/0/pvc_uid", Value::Null),
        ("/native_pool/cleanup/members/1/name", json!("other-member")),
        ("/native_pool/cleanup/members/1/uid", json!("other-uid")),
    ] {
        let mut candidate = value.clone();
        *candidate.pointer_mut(path).unwrap() = replacement;
        let candidate: SandboxHome = serde_json::from_value(candidate).unwrap();
        assert_ne!(original, candidate, "{path}");
        let candidate_observation = observe_prepared_home(Some(&candidate)).unwrap();
        assert!(
            !same_native_home_pool(pool, candidate_observation.native_pool.as_ref().unwrap()),
            "{path}"
        );
        assert_home_comparison(&original, &candidate);
    }

    let mut reordered = original.clone();
    let members = &mut reordered
        .native_pool
        .as_mut()
        .unwrap()
        .cleanup
        .as_mut()
        .unwrap()
        .members;
    members.swap(0, 1);
    assert_home_comparison(&original, &reordered);
    let mut shorter = original.clone();
    shorter
        .native_pool
        .as_mut()
        .unwrap()
        .cleanup
        .as_mut()
        .unwrap()
        .members
        .pop();
    assert_home_comparison(&original, &shorter);
}
