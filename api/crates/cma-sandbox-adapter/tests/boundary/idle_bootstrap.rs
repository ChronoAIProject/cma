use cma_sandbox_adapter::idle_bootstrap::{
    decode_idle_bootstrap, idle_bootstrap_container, idle_bootstrap_image, IDLE_BOOTSTRAP_SCRIPT,
};
use k8s_openapi::api::core::v1::ContainerStatus;
use serde::Deserialize;
use serde_json::{json, Value};

fn runtime() -> Value {
    json!({
        "name": "runtime", "ready": false, "image": "fixture", "imageID": "fixture",
        "containerID": "container", "restartCount": 1,
        "state": {"running": {"startedAt": "2026-12-31T20:00:00Z"}},
        "lastState": {"terminated": {"reason": "Error", "exitCode": 2, "finishedAt": "2026-12-31T19:59:59Z"}},
    })
}

#[test]
fn idle_bootstrap_checks_the_original_runtime_state() {
    let image = b"fixture@sha256:3c5bccfabe8d20bd1fb5900cbfb2958878a316d75cfd1d186bcbfcf91c6fbf28";
    assert!(idle_bootstrap_image(image));
    let mut wrong_image = *image;
    wrong_image[image.len() - 1] = b'9';
    assert!(!idle_bootstrap_image(&wrong_image));
    assert!(!idle_bootstrap_image(&image[..image.len() - 1]));
    assert!(!IDLE_BOOTSTRAP_SCRIPT.is_empty());

    let candidate: ContainerStatus = serde_json::from_value(runtime()).unwrap();
    assert_eq!(
        idle_bootstrap_container(&candidate),
        Ok(Some(("container", 1)))
    );
    for (key, value) in [
        ("/state", Value::Null),
        ("/state/running/startedAt", Value::Null),
        ("/state/waiting", json!({})),
        ("/state/terminated", json!({"exitCode":2})),
        ("/restartCount", json!(0)),
        ("/lastState/terminated/reason", json!("Completed")),
        ("/lastState/terminated/exitCode", json!(1)),
        ("/lastState/terminated/finishedAt", Value::Null),
    ] {
        let mut row = runtime();
        let (parent, key) = key.rsplit_once('/').unwrap();
        row.pointer_mut(parent).unwrap()[key] = value;
        let row: ContainerStatus = serde_json::from_value(row).unwrap();
        assert_eq!(idle_bootstrap_container(&row), Ok(None), "{key}");
    }
    for id in [None, Some(String::new()), Some("é".repeat(257))] {
        let row = ContainerStatus {
            container_id: id,
            ..candidate.clone()
        };
        assert_eq!(
            idle_bootstrap_container(&row),
            Err("idle runtime container identity is absent")
        );
    }
    let bound = ContainerStatus {
        container_id: Some("é".repeat(256)),
        ..candidate
    };
    assert!(matches!(idle_bootstrap_container(&bound), Ok(Some((id, 1))) if id.len() == 512));
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u32,
    pid_start_ticks: u64,
    binary_sha256: String,
    process_sha256: String,
}

fn inspect(output: &[u8]) -> Result<Option<Receipt>, &'static str> {
    decode_idle_bootstrap(output, |proof: &Receipt| {
        (
            proof.version,
            proof.pid_start_ticks,
            &proof.binary_sha256,
            proof.process_sha256.as_bytes(),
        )
    })
}

#[test]
fn idle_bootstrap_checks_the_received_process_evidence() {
    assert_eq!(
        inspect(b"{"),
        Err("idle bootstrap inspection returned invalid evidence")
    );
    assert_eq!(inspect(br#"{"status":"busy","proof":{}}"#), Ok(None));
    assert_eq!(
        inspect(br#"{"status":"idle","proof":{}}"#),
        Err("idle bootstrap process proof is incomplete")
    );
    let original = json!({
        "status": "idle", "proof": {"version": 1, "pid_start_ticks": 1,
            "binary_sha256": "5a39d8c147fb9061e85831aa5fc7f42c405374719c4bc6d040e94dd2f997939b",
            "process_sha256": "f".repeat(64)},
    });
    assert!(matches!(
        inspect(&serde_json::to_vec(&original).unwrap()),
        Ok(Some(Receipt {
            pid_start_ticks: 1,
            ..
        }))
    ));
    for (key, value) in [
        ("version", json!(2)),
        ("pid_start_ticks", json!(0)),
        ("binary_sha256", json!("wrong")),
        ("process_sha256", json!("0".repeat(63))),
        ("process_sha256", json!("F".repeat(64))),
    ] {
        let mut proof = original.clone();
        proof["proof"][key] = value;
        assert_eq!(
            inspect(&serde_json::to_vec(&proof).unwrap()),
            Err("idle bootstrap process proof is invalid"),
            "{key}"
        );
    }
    let mut unknown = original;
    unknown["proof"]["surplus"] = json!(0);
    assert_eq!(
        inspect(&serde_json::to_vec(&unknown).unwrap()),
        Err("idle bootstrap process proof is incomplete")
    );
}
