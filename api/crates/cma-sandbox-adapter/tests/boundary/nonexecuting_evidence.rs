use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_adapter::nonexecuting_evidence::{IdleBootstrapProof, NonexecutingRuntimeProof};

const TERMINATED: &str = concat!(
    r#"{"version":1,"handle":"runtime-a","request_sha256":"request-digest","home_identity":"home-a","#,
    r#""sandbox_generation":7,"sandbox_resource_version":"12","pod_name":"pod-a","pod_uid":"uid-a","#,
    r#""pod_resource_version":"13","runtime_container_id":"containerd://fixture","runtime_restart_count":0,"#,
    r#""state_sha256":"state-digest"}"#,
);

const IDLE: &str = concat!(
    r#"{"version":2,"idle_bootstrap":{"version":1,"pid_start_ticks":1234,"binary_sha256":"binary-digest","#,
    r#""process_sha256":"process-digest"},"handle":"runtime-a","request_sha256":"request-digest","#,
    r#""home_identity":"home-a","sandbox_generation":7,"sandbox_resource_version":"12","pod_name":"pod-a","#,
    r#""pod_uid":"uid-a","pod_resource_version":"13","runtime_container_id":"containerd://fixture","#,
    r#""runtime_restart_count":0,"state_sha256":"state-digest"}"#,
);

#[test]
fn nonexecuting_evidence_preserves_both_persisted_encodings() {
    let terminated: NonexecutingRuntimeProof = serde_json::from_str(TERMINATED).unwrap();
    assert_eq!(terminated.handle, RuntimeHandle("runtime-a".into()));
    assert_eq!(terminated.idle_bootstrap, None);
    assert_eq!(serde_json::to_string(&terminated).unwrap(), TERMINATED);

    let idle: NonexecutingRuntimeProof = serde_json::from_str(IDLE).unwrap();
    assert_eq!(
        idle,
        NonexecutingRuntimeProof {
            version: 2,
            idle_bootstrap: Some(IdleBootstrapProof {
                version: 1,
                pid_start_ticks: 1234,
                binary_sha256: "binary-digest".into(),
                process_sha256: "process-digest".into(),
            }),
            ..terminated
        }
    );
    assert_eq!(serde_json::to_string(&idle).unwrap(), IDLE);
}

#[test]
fn nonexecuting_evidence_refuses_unknown_fields_at_both_levels() {
    let mut evidence: serde_json::Value = serde_json::from_str(IDLE).unwrap();
    evidence["unknown"] = serde_json::json!(true);
    assert!(serde_json::from_value::<NonexecutingRuntimeProof>(evidence.clone()).is_err());
    evidence.as_object_mut().unwrap().remove("unknown");
    evidence["idle_bootstrap"]["unknown"] = serde_json::json!(true);
    assert!(serde_json::from_value::<NonexecutingRuntimeProof>(evidence).is_err());
}
