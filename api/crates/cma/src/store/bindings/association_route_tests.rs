use super::*;

#[test]
fn capture_channel_uses_the_sealed_binding_owner_and_version() {
    let owner = SubjectId::new("test-owner");
    let bindings = ["binding-a".to_string()];
    let mut row = doc! {
        "_id": "bot-a", "owner": owner.as_str(), "revision": 2i64, "deleted": false,
        "bot": {
            "bot_id": "bot-a", "owner": owner.as_str(), "revision": 2i64, "state": "active",
            "request": {"connection_ref": "shared-test-connection"},
            "resources": {"channel": {"channel_id": "channel-a", "binding_id": "binding-a", "version": 8i64}},
        },
    };
    let target = route_target(&row, &bindings, &owner).unwrap();
    assert_eq!(target.channel_id, "channel-a");
    assert_eq!(target.connection_ref, "shared-test-connection");
    assert_eq!(target.binding_id, "binding-a");
    assert_eq!(target.version, 8);
    assert!(route_target(&row, &["sibling-binding".into()], &owner).is_err());
    assert!(route_target(&row, &bindings, &SubjectId::new("other-owner")).is_err());
    row.insert("revision", 3i64);
    assert!(route_target(&row, &bindings, &owner).is_err());
}
