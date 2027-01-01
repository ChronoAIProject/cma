use cma_sandbox_domain::capabilities::{RuntimeCapabilities, RuntimeCapability::*};

#[test]
fn first_missing_requirement_stops_request_iteration() {
    let offered = RuntimeCapabilities::new([Usage, Conversation, Usage]);
    let required = [Usage, Conversation, Steer, Interrupt]
        .into_iter()
        .inspect(|capability| assert_ne!(*capability, Interrupt));

    assert_eq!(offered.require(required), Err(Steer));
    assert_eq!(offered.require([]), Ok(()));
}

#[test]
fn runtime_grants_keep_the_retained_order_and_wire_tags() {
    let offered: RuntimeCapabilities = serde_json::from_str(
        r#"["resources","usage","interrupt","steer","snapshot","conversation","snapshot"]"#,
    )
    .unwrap();

    assert_eq!(
        offered.iter().collect::<Vec<_>>(),
        [Conversation, Snapshot, Steer, Interrupt, Usage, Resources]
    );
    assert_eq!(
        serde_json::to_string(&offered).unwrap(),
        r#"["conversation","snapshot","steer","interrupt","usage","resources"]"#
    );
    assert!(serde_json::from_str::<RuntimeCapabilities>(r#"["Usage"]"#).is_err());
    assert!(serde_json::from_str::<RuntimeCapabilities>(r#"{"usage":true}"#).is_err());
    assert_eq!(
        serde_json::to_string(&RuntimeCapabilities::default()).unwrap(),
        "[]"
    );
}
