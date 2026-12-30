use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use serde_json::json;

#[test]
fn runtime_environment_uses_exact_handle_version_and_generation() {
    let first = RuntimeBinding {
        boot_id: Some("old process".into()),
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(8),
        bound_at: "old time".into(),
    };
    let mut current = RuntimeBinding {
        boot_id: Some("new process".into()),
        bound_at: "new time".into(),
        ..first.clone()
    };
    assert!(first.same_environment(&current));
    current.provision_generation = None;
    assert!(!first.same_environment(&current));
    current.provision_generation = Some(8);
    current.runtime_version = "another image".into();
    assert!(!first.same_environment(&current));
    current.runtime_version = first.runtime_version.clone();
    current.runtime_id = "replacement".into();
    assert!(!first.same_environment(&current));

    let wire = json!({"runtime_id":"runtime","runtime_version":"image","bound_at":"old time"});
    let legacy: RuntimeBinding = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(legacy.provision_generation, None);
    assert_eq!(legacy.boot_id, None);
    assert_eq!(serde_json::to_value(legacy).unwrap(), wire);
}
