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

    let complete = json!({
        "boot_id":"a0".repeat(16),
        "runtime_id":"runtime",
        "runtime_version":"image",
        "provision_generation":8,
        "bound_at":"old time",
    });
    let retained: RuntimeBinding = serde_json::from_value(complete.clone()).unwrap();
    assert!(retained.valid_boot_id());
    assert_eq!(serde_json::to_value(retained).unwrap(), complete);

    let mut unknown = wire;
    unknown["unrecognized_field"] = json!("value");
    assert!(serde_json::from_value::<RuntimeBinding>(unknown).is_err());
}

#[test]
fn retained_runtime_equality_includes_boot_and_binding_time() {
    use cma_sandbox_domain::runtime_binding::same_runtime_binding;
    let old = RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: Some(3),
        bound_at: "first".into(),
    };
    assert!(same_runtime_binding(&old, &old.clone()));
    let mut next = old.clone();
    next.boot_id = Some("a".repeat(32));
    assert!(old.same_environment(&next));
    assert!(!same_runtime_binding(&old, &next));
    next = old.clone();
    next.bound_at = "second".into();
    assert!(old.same_environment(&next));
    assert!(!same_runtime_binding(&old, &next));
}

#[test]
fn retained_boot_id_requires_exact_lower_hex_and_a_generation() {
    let mut runtime = RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        provision_generation: None,
        bound_at: "at".into(),
    };
    assert!(runtime.valid_boot_id());
    runtime.boot_id = Some("a0".repeat(16));
    assert!(!runtime.valid_boot_id());
    runtime.provision_generation = Some(0);
    assert!(runtime.valid_boot_id());
    for invalid in [
        "A0".repeat(16),
        "a".repeat(31),
        "a".repeat(33),
        "é".repeat(16),
        "g".repeat(32),
    ] {
        runtime.boot_id = Some(invalid);
        assert!(!runtime.valid_boot_id());
    }
}

#[test]
fn runtime_binding_codec_keeps_field_order_defaults_and_refusals() {
    mod original {
        #[derive(Debug, serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        pub(super) struct RuntimeBinding {
            #[serde(default)]
            pub(super) boot_id: Option<String>,
            pub(super) runtime_id: String,
            pub(super) runtime_version: String,
            #[serde(default)]
            pub(super) provision_generation: Option<u64>,
            pub(super) bound_at: String,
        }
    }

    for stored in [
        r#"{"runtime_id":"runtime","runtime_version":"image","bound_at":"then"}"#,
        r#"{"boot_id":"old","runtime_id":"runtime","runtime_version":"image","provision_generation":12,"bound_at":"then"}"#,
    ] {
        let binding: RuntimeBinding = serde_json::from_str(stored).unwrap();
        let original: original::RuntimeBinding = serde_json::from_str(stored).unwrap();
        assert_eq!(binding.boot_id, original.boot_id);
        assert_eq!(binding.runtime_id, original.runtime_id);
        assert_eq!(binding.runtime_version, original.runtime_version);
        assert_eq!(binding.provision_generation, original.provision_generation);
        assert_eq!(binding.bound_at, original.bound_at);
        assert_eq!(serde_json::to_string(&binding).unwrap(), stored);
    }

    let positional: RuntimeBinding =
        serde_json::from_str(r#"["old","runtime","image",12,"then"]"#).unwrap();
    assert_eq!(positional.boot_id.as_deref(), Some("old"));
    assert_eq!(positional.provision_generation, Some(12));

    for malformed in [
        r#"{"runtime_id":"runtime","runtime_version":"image"}"#,
        r#"{"runtime_id":"runtime","runtime_version":"image","bound_at":"then","unknown":0}"#,
        r#"{"runtime_id":"runtime","runtime_id":"duplicate","runtime_version":"image","bound_at":"then"}"#,
        r#"["old","runtime","image",12]"#,
        "42",
    ] {
        assert_eq!(
            serde_json::from_str::<RuntimeBinding>(malformed)
                .unwrap_err()
                .to_string(),
            serde_json::from_str::<original::RuntimeBinding>(malformed)
                .unwrap_err()
                .to_string(),
        );
    }
}
