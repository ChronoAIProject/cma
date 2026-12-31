use cma_sandbox_domain::retained_launch_protocol::LaunchInputProtocol;
use cma_types::LaunchId;
use serde_json::json;

#[test]
fn protocol_equality_and_binding_keep_distinct_evidence() {
    let launch = LaunchId("lch_example".into());
    let original = LaunchInputProtocol::from_retained_fields(
        launch.clone(),
        "fingerprint".into(),
        "created".into(),
        "initiation".into(),
    );
    let wire = json!({
        "schema_version": 1,
        "launch_id": "lch_example",
        "command_fingerprint": "fingerprint",
        "created_at": "created",
        "initiation_sha256": "initiation"
    });
    assert_eq!(serde_json::to_value(&original).unwrap(), wire);
    assert_eq!(
        serde_json::from_value::<LaunchInputProtocol>(wire.clone()).unwrap(),
        original
    );
    assert!(original.binds_launch(&launch, "fingerprint", "created"));
    for (field, changed, binds) in [
        ("schema_version", json!(2), false),
        ("launch_id", json!("lch_foreign"), false),
        ("command_fingerprint", json!("foreign"), false),
        ("created_at", json!("other_time"), false),
        ("initiation_sha256", json!("other_digest"), true),
    ] {
        let mut changed_wire = wire.clone();
        changed_wire[field] = changed;
        let changed: LaunchInputProtocol = serde_json::from_value(changed_wire).unwrap();
        assert_ne!(original, changed, "{field}");
        assert_eq!(
            changed.binds_launch(&launch, "fingerprint", "created"),
            binds,
            "{field}"
        );
    }
}
