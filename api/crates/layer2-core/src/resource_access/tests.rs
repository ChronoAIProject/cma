use super::*;

#[test]
fn attribution_wire_shapes_remain_compatible_with_command_receipts() {
    let person = |subject: &str| ResourceOwner::Person {
        subject: crate::SubjectId::new(subject),
    };
    let serialized = serde_json::to_value(person("owner")).unwrap();
    assert_eq!(
        serialized,
        serde_json::json!({"kind":"person","subject":"owner"})
    );
    let old: crate::sandbox::agent_io::AgentOwner = serde_json::from_value(serialized).unwrap();
    assert_eq!(old, person("owner"));
    assert!(serde_json::from_value::<OrganizationRole>(serde_json::json!("owner")).is_err());
}
