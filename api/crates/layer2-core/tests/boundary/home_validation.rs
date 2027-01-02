use layer2_core::{
    SandboxId,
    sandbox::{SandboxHome, SandboxModelError},
};
use serde_json::json;

fn attached() -> SandboxHome {
    let policy = json!({
        "mode": "native_vct_full_home_v2",
        "storage_class": "storage",
        "capacity_gib": 8
    });
    let request = json!({
        "pool": {
            "spec": {
                "cold_canary": false,
                "generation": 0,
                "image": {
                    "uri": format!("registry.example/runtime@sha256:{}", "a".repeat(64)),
                    "labels": {
                        "dev.chrono.cma.runtime-contract": "4",
                        "dev.chrono.cma.runtime-bootstrap": "1",
                        "dev.chrono.cma.home-layout": "2"
                    }
                },
                "cpu_millis": 1000,
                "memory_mib": 2048,
                "home": policy
            },
            "pod_policy": {"service_account": "runtime", "image_pull_secrets": []},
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
        "runtime_generation": 1
    });
    let claim = json!({
        "request": request,
        "name": "claim",
        "uid": "claim-uid",
        "resource_version": "17",
        "sandbox_name": "member"
    });
    let mut home: SandboxHome = serde_json::from_value(json!({
        "request": request["home"],
        "receipt": {
            "native_authority": {"claim": claim, "sandbox_uid": "pod-uid", "pvc_uid": "pvc-uid"},
            "volume_id": "volume",
            "request_sha256": "",
            "storage_reference": "home-member",
            "storage_generation": "pvc-uid"
        },
        "native_pool": {
            "request": request,
            "claim": claim,
            "cleanup": {"request": request, "claim": claim, "members": []}
        }
    }))
    .unwrap();
    home.receipt.as_mut().unwrap().request_sha256 = home.request.computed_sha256();
    home
}

#[test]
fn home_validation_keeps_first_error_and_exact_storage() {
    let mut home = attached();
    let sandbox = SandboxId("sandbox".into());
    let invalid_home = Err(SandboxModelError::invalid_value("sandbox.home"));
    let invalid_native = Err(SandboxModelError::invalid_value("sandbox.home.native_pool"));
    assert_eq!(home.validate(&sandbox), Ok(()));

    home.native_pool
        .as_mut()
        .unwrap()
        .request
        .runtime_generation = 0;
    assert_eq!(home.validate(&SandboxId("foreign".into())), invalid_home);
    home.receipt.as_mut().unwrap().request_sha256 = "wrong".into();
    assert_eq!(home.validate(&sandbox), invalid_home);
    home.receipt.as_mut().unwrap().request_sha256 = home.request.computed_sha256();
    assert_eq!(home.validate(&sandbox), invalid_native);

    let mut home = attached();
    home.released = true;
    assert_eq!(home.validate(&sandbox), invalid_home);
    home.native_pool.as_mut().unwrap().cleaned = true;
    assert_eq!(home.validate(&sandbox), Ok(()));
    let native = home.native_pool.as_mut().unwrap();
    native.claim.as_mut().unwrap().sandbox_name = Some("other".into());
    native
        .cleanup
        .as_mut()
        .unwrap()
        .claim
        .as_mut()
        .unwrap()
        .sandbox_name = Some("other".into());
    assert_eq!(home.validate(&sandbox), invalid_home);
    home.receipt = None;
    assert_eq!(home.validate(&sandbox), Ok(()));
}

#[test]
fn native_pool_validation_keeps_recorded_authority() {
    let home = attached();
    let original = home.native_pool.unwrap();
    let invalid = Err(SandboxModelError::invalid_value("sandbox.home.native_pool"));
    assert_eq!(original.validate_for(&home.request), Ok(()));

    let mut wrong_home = home.request.clone();
    wrong_home.volume_id = "other".into();
    assert_eq!(original.validate_for(&wrong_home), invalid);

    let mut native = original.clone();
    native
        .claim
        .as_mut()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .labels
        .insert("fixture".into(), "other".into());
    assert_eq!(native.validate_for(&home.request), invalid);
    let mut native = original.clone();
    native.claim.as_mut().unwrap().resource_version.clear();
    assert_eq!(native.validate_for(&home.request), invalid);

    let mut native = original.clone();
    let cleanup = native.cleanup.as_mut().unwrap();
    cleanup.request.runtime_generation += 1;
    cleanup.claim.as_mut().unwrap().request = cleanup.request.clone();
    assert!(cleanup.validate().is_ok());
    assert_eq!(native.validate_for(&home.request), invalid);

    let mut native = original.clone();
    native
        .cleanup
        .as_mut()
        .unwrap()
        .claim
        .as_mut()
        .unwrap()
        .sandbox_name = Some("other".into());
    assert_eq!(native.validate_for(&home.request), invalid);
    native.claim.as_mut().unwrap().sandbox_name = None;
    assert_eq!(native.validate_for(&home.request), Ok(()));
    native.cleanup = None;
    native.cleaned = true;
    assert_eq!(native.validate_for(&home.request), invalid);
}
