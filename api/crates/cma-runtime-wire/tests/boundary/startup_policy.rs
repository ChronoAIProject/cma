use cma_runtime_wire::{
    runtime_failure::WireValueError, runtime_startup_policy::RuntimeStartupPolicyObservation,
    runtime_status::RuntimeStatusRequest, wire::ResponseFrame,
};

#[test]
fn legacy_startup_policy_decodes_only_a_matching_status_frame() {
    let legacy = br#"{"t":"runtime_status","sandbox_id":"sandbox","generation":12,"home_identity":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","boot_id":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","installation_ready":true,"credential_ready":true,"restore_pending":false,"agent_processes":1}"#;
    let frame: ResponseFrame = serde_json::from_slice(legacy).unwrap();
    assert!(matches!(frame, ResponseFrame::RuntimeStatus(_)));
    assert_eq!(serde_json::to_vec(&frame).unwrap(), legacy);
    let mut request = RuntimeStatusRequest {
        sandbox_id: "sandbox".into(),
        generation: 12,
        home_identity: "a".repeat(43),
    };
    assert_eq!(
        RuntimeStartupPolicyObservation::decode(legacy, &request).unwrap(),
        None
    );
    assert_eq!(
        RuntimeStartupPolicyObservation::decode(
            br#"{"t":"cache_skill_archive","sha256":"digest"}"#,
            &request,
        ),
        Err(WireValueError::Rejected(
            "runtime startup policy observation is invalid".into()
        ))
    );
    request.generation = 13;
    assert_eq!(
        RuntimeStartupPolicyObservation::decode(legacy, &request),
        Err(WireValueError::Rejected(
            "runtime status does not prove the requested identity".into()
        ))
    );
}
