use cma_sandbox_domain::agent_settings_validation::{
    valid_agent_settings_model, valid_agent_settings_prompt, validate_agent_settings,
};
use cma_sandbox_domain::SandboxModelError;

#[test]
fn validation_reports_the_original_field_and_byte_limits() {
    assert!(valid_agent_settings_model(&"é".repeat(128)));
    assert!(!valid_agent_settings_model(&"é".repeat(129)));
    assert!(!valid_agent_settings_model("model\u{00a0}"));
    assert!(!valid_agent_settings_model("model\u{0085}a"));
    assert!(valid_agent_settings_model("model v2"));

    assert!(valid_agent_settings_prompt(&"é".repeat(16_384)));
    assert!(!valid_agent_settings_prompt(&"é".repeat(16_385)));
    assert!(valid_agent_settings_prompt(""));
    assert!(!valid_agent_settings_prompt("prompt\0"));

    assert_eq!(
        validate_agent_settings("", Some("\0")),
        Err(SandboxModelError::InvalidValue { field: "agent.settings.model" }),
    );
    assert_eq!(
        validate_agent_settings("model", Some("\0")),
        Err(SandboxModelError::InvalidValue { field: "agent.settings.system_prompt" }),
    );
    assert_eq!(validate_agent_settings("model", None), Ok(()));
}
