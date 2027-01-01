use cma_conversation_service::relay_maintenance::Call;

type FixtureCall = Call<String, u8>;

#[test]
fn maintenance_control_envelope_keeps_the_existing_wire_fields() {
    let wire = br#"{"transport":"local","handle":"runtime-a","request":42}"#;
    let decoded: FixtureCall = serde_json::from_slice(wire).unwrap();
    assert_eq!(serde_json::to_vec(&decoded).unwrap().as_slice(), &wire[..]);
}

#[test]
fn maintenance_control_envelope_refuses_unknown_or_missing_fields() {
    let unknown = br#"{"transport":"local","handle":"runtime-a","request":42,"new":true}"#;
    let missing = br#"{"transport":"local","handle":"runtime-a"}"#;
    assert!(serde_json::from_slice::<FixtureCall>(unknown).is_err());
    assert!(serde_json::from_slice::<FixtureCall>(missing).is_err());
}
