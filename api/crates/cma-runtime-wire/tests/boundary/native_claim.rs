use cma_runtime_wire::agent_sandbox::pool::claim::NativePoolClaim;

#[test]
fn claim_preserves_provider_request_and_version_without_defaulting_identity() {
    const ORIGINAL: &[u8] =
        br#"{"request":{"generation":7},"name":"claim","uid":"claim-uid","resource_version":"002","sandbox_name":null}"#;
    let mut claim: NativePoolClaim<serde_json::Value> = serde_json::from_slice(ORIGINAL).unwrap();
    assert_eq!(claim.request["generation"], 7);
    assert_eq!(claim.resource_version, "002");
    assert_eq!(claim.sandbox_name, None);
    assert_eq!(serde_json::to_vec(&claim).unwrap(), ORIGINAL);

    claim.sandbox_name = Some("sandbox".to_owned());
    let assigned = serde_json::to_value(&claim).unwrap();
    assert_eq!(assigned["sandbox_name"], "sandbox");
    let mut unknown = assigned.clone();
    unknown["other_uid"] = "different".into();
    assert!(serde_json::from_value::<NativePoolClaim<serde_json::Value>>(unknown).is_err());
    let mut missing = assigned;
    missing.as_object_mut().unwrap().remove("uid");
    assert!(serde_json::from_value::<NativePoolClaim<serde_json::Value>>(missing).is_err());
}
