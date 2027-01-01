use cma_sandbox_domain::agent_preference_record::AgentPreferences;
use cma_sandbox_domain::agent_setting_record::AgentSettings;
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
use serde_json::{json, to_value};

#[test]
fn settings_keep_exact_prompt_presence_and_permissions() {
    let settings = AgentSettings {
        model: "retained-model".into(),
        reasoning_effort: ThinkingEffort::High,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    };
    assert_eq!(settings, settings.clone());
    for changed in [
        AgentSettings {
            model: "changed-model".into(),
            ..settings.clone()
        },
        AgentSettings {
            reasoning_effort: ThinkingEffort::Low,
            ..settings.clone()
        },
        AgentSettings {
            permission_mode: PermissionLevel::Autonomous,
            ..settings.clone()
        },
        AgentSettings {
            system_prompt: Some(String::new()),
            ..settings.clone()
        },
    ] {
        assert_ne!(settings, changed);
    }
    assert_eq!(
        to_value(&settings).unwrap(),
        json!({"model":"retained-model", "reasoning_effort":"high", "permission_mode":"guarded"})
    );
    let with_prompt = AgentSettings {
        system_prompt: Some("original".into()),
        ..settings
    };
    assert_ne!(
        with_prompt,
        AgentSettings {
            system_prompt: Some("replacement".into()),
            ..with_prompt.clone()
        }
    );
}

#[test]
fn preferences_keep_nested_title_and_revision() {
    let retained = AgentPreferences {
        title: Some("original".into()),
        revision: 9,
    };
    assert_eq!(retained, retained.clone());
    assert_ne!(
        retained,
        AgentPreferences {
            revision: 10,
            ..retained.clone()
        }
    );
    assert_ne!(
        retained,
        AgentPreferences {
            title: None,
            ..retained.clone()
        }
    );
    assert_ne!(
        retained,
        AgentPreferences {
            title: Some("new".into()),
            ..retained.clone()
        }
    );
    assert_eq!(
        to_value(&retained).unwrap(),
        json!({"title":"original", "revision":9})
    );
    assert_eq!(
        to_value(AgentPreferences::default()).unwrap(),
        json!({"revision":0})
    );
}

#[test]
fn settings_validation_preserves_order_and_exact_limits() {
    use cma_sandbox_domain::SandboxModelError;

    let mut settings = AgentSettings {
        model: "\u{2000}model".into(),
        reasoning_effort: ThinkingEffort::High,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: Some("before\0after".into()),
    };
    let model_error = Err(SandboxModelError::invalid_value("agent.settings.model"));
    let prompt_error = Err(SandboxModelError::invalid_value(
        "agent.settings.system_prompt",
    ));
    assert_eq!(settings.validate(), model_error);
    settings.model = "é".repeat(128);
    assert_eq!(settings.validate(), prompt_error);
    settings.system_prompt = Some("é".repeat(16_384));
    assert_eq!(settings.validate(), Ok(()));
    settings.system_prompt.as_mut().unwrap().push('a');
    assert_eq!(settings.validate(), prompt_error);
    settings.system_prompt = Some(String::new());
    assert_eq!(settings.validate(), Ok(()));
    settings.system_prompt = Some("  control \u{0085} is allowed  ".into());
    assert_eq!(settings.validate(), Ok(()));
    settings.system_prompt = None;
    assert_eq!(settings.validate(), Ok(()));
    settings.model.push('a');
    assert_eq!(settings.validate(), model_error);
    settings.model = "model\u{0085}id".into();
    assert_eq!(settings.validate(), model_error);
}
