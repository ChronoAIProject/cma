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

#[test]
fn runtime_status_request_keeps_identity_refusals() {
    let good_home = "a".repeat(43);
    let wide = "é".repeat(128);
    let too_wide = "é".repeat(129);
    let short_home = "a".repeat(42);
    let invalid_home = format!("{}.a", "a".repeat(41));
    let refused = Err(WireValueError::Rejected(
        "runtime status identity is invalid".into(),
    ));
    for (sandbox, generation, home, expected) in [
        (wide.as_str(), 1, good_home.as_str(), Ok(())),
        ("internal space", u64::MAX, good_home.as_str(), Ok(())),
        (too_wide.as_str(), 1, good_home.as_str(), refused.clone()),
        ("", 1, good_home.as_str(), refused.clone()),
        ("sandbox\u{2003}", 1, good_home.as_str(), refused.clone()),
        ("sand\u{0080}box", 1, good_home.as_str(), refused.clone()),
        ("sandbox", 0, good_home.as_str(), refused.clone()),
        ("sandbox", 1, short_home.as_str(), refused.clone()),
        ("sandbox", 1, invalid_home.as_str(), refused),
    ] {
        let request = RuntimeStatusRequest {
            sandbox_id: sandbox.into(),
            generation,
            home_identity: home.into(),
        };
        assert_eq!(request.validate(), expected);
    }
}

#[test]
fn runtime_status_binds_identity_and_readiness_in_refusal_order() {
    use cma_runtime_wire::runtime_status::RuntimeStatus;

    let ready: RuntimeStatus = serde_json::from_str(
        r#"{"sandbox_id":"sandbox-7","generation":7,"home_identity":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","boot_id":"0123456789abcdef0123456789abcdef","installation_ready":true,"credential_ready":true,"restore_pending":false,"agent_processes":16}"#,
    )
    .unwrap();
    let mut request = RuntimeStatusRequest {
        sandbox_id: "sandbox-7".into(),
        generation: 7,
        home_identity: "a".repeat(43),
    };
    assert_eq!(ready.validate_for(&request), Ok(()));
    let identity = ready.ready_process_identity().unwrap();
    assert_eq!(identity.sandbox_id, "sandbox-7");
    assert_eq!(identity.generation, 7);
    assert_eq!(identity.home_identity, "a".repeat(43));
    assert_eq!(identity.boot_id, "0123456789abcdef0123456789abcdef");

    let invalid_request = Err(WireValueError::Rejected(
        "runtime status identity is invalid".into(),
    ));
    let invalid_status = Err(WireValueError::Rejected(
        "runtime status does not prove the requested identity".into(),
    ));
    let mut wrong = ready.clone();
    wrong.agent_processes = 17;
    assert_eq!(wrong.validate_for(&request), invalid_status);
    request.generation = 0;
    assert_eq!(wrong.validate_for(&request), invalid_request);
    request.generation = 8;
    assert_eq!(ready.validate_for(&request), invalid_status);
    request.generation = 7;
    request.sandbox_id = "other-sandbox".into();
    assert_eq!(ready.validate_for(&request), invalid_status);
    request.sandbox_id = "sandbox-7".into();
    request.home_identity = "b".repeat(43);
    assert_eq!(ready.validate_for(&request), invalid_status);
    request.home_identity = "a".repeat(43);
    wrong = ready.clone();
    wrong.boot_id.make_ascii_uppercase();
    assert_eq!(wrong.validate_for(&request), invalid_status);

    let mut retained = ready.clone();
    retained.installation_ready = false;
    retained.restore_pending = true;
    retained.agent_processes = 0;
    assert_eq!(retained.validate_for(&request), Ok(()));
    assert_eq!(
        retained.ready_process_identity(),
        Err(WireValueError::Unavailable(
            "agent_process_restart_runtime_unready".into()
        ))
    );
    retained.restore_pending = false;
    assert_eq!(retained.validate_for(&request), invalid_status);
    assert_eq!(
        retained.ready_process_identity(),
        Err(WireValueError::Rejected(
            "runtime status does not prove the requested identity".into()
        ))
    );
}
