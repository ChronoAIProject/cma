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
