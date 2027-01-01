use cma_sandbox_domain::sandbox_origin::SandboxOrigin;
use serde_json::json;

#[test]
fn origin_replay_keys_keep_the_source_namespace() {
    let manual = SandboxOrigin::Manual;
    assert_eq!(manual.replay_key(), None);
    assert_eq!(
        serde_json::to_value(manual).unwrap(),
        json!({"type": "manual"})
    );

    let trigger = SandboxOrigin::Trigger {
        launch_id: "shared".into(),
    };
    let lifecycle = SandboxOrigin::Lifecycle {
        operation_id: "shared".into(),
    };
    assert_eq!(trigger.replay_key(), Some(("trigger", "shared")));
    assert_eq!(lifecycle.replay_key(), Some(("lifecycle", "shared")));
    assert!(trigger.matches_retained(&trigger));
    assert!(lifecycle.matches_retained(&lifecycle));
    assert!(!trigger.matches_retained(&lifecycle));
    assert!(!trigger.matches_retained(&SandboxOrigin::Manual));
    assert!(!trigger.matches_retained(&SandboxOrigin::Trigger {
        launch_id: "Shared".into(),
    }));
    assert!(!lifecycle.matches_retained(&SandboxOrigin::Lifecycle {
        operation_id: "shared ".into(),
    }));
    for (origin, wire) in [
        (trigger, json!({"type": "trigger", "launch_id": "shared"})),
        (
            lifecycle,
            json!({"type": "lifecycle", "operation_id": "shared"}),
        ),
    ] {
        assert_eq!(serde_json::to_value(&origin).unwrap(), wire);
        assert_eq!(
            serde_json::from_value::<SandboxOrigin>(wire).unwrap(),
            origin
        );
    }
    assert_eq!(
        serde_json::from_value::<SandboxOrigin>(json!({"type": "manual", "launch_id": "extra"}))
            .unwrap(),
        SandboxOrigin::Manual
    );
    let error = serde_json::from_value::<SandboxOrigin>(json!({
        "type": "trigger", "launch_id": "shared", "unrelated": true
    }))
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "unknown field `unrelated`, expected `launch_id`"
    );
}

#[test]
fn origin_validation_refuses_controls_and_overlong_text() {
    assert!(SandboxOrigin::Manual.is_valid());
    for (value, valid) in [
        (String::new(), false),
        ("\u{2003} ".into(), false),
        ("some\u{9f}text".into(), false),
        ("\ntext".into(), false),
        (" x ".into(), true),
        ("é".repeat(64), true),
        ("é".repeat(64) + "x", false),
    ] {
        assert_eq!(
            SandboxOrigin::Trigger {
                launch_id: value.clone()
            }
            .is_valid(),
            valid
        );
        assert_eq!(
            SandboxOrigin::Lifecycle {
                operation_id: value
            }
            .is_valid(),
            valid
        );
    }
}
