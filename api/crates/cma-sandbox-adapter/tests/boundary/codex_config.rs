use cma_runtime_wire::agent::{PermissionLevel, RuntimeOptions};
use cma_sandbox_adapter::codex_config::{render_config, CodexConfig};

#[test]
fn codex_configuration_preserves_original_permissions_and_mode() {
    let mut config = CodexConfig {
        default_model: "default-model".into(),
        managed_base_url: "\u{2003}".into(),
        managed_wire_api: "responses".into(),
    };
    let mut options = RuntimeOptions::default();
    options.model = Some("\u{2003}".into());
    let blank = render_config(&options, &config).unwrap_err();
    assert_eq!(blank.to_string(), "runtime rejected request: Codex model is empty");

    options.model = None;
    let missing = render_config(&options, &config).unwrap_err();
    assert_eq!(missing.to_string(), "runtime rejected request: managed model access requires a loopback provider configuration");

    options.own_credential = true;
    let guarded = render_config(&options, &config).unwrap();
    assert!(guarded.contains("model = \"default-model\"\n"));
    assert!(guarded.contains("approval_policy = \"on-request\"\nsandbox_mode = \"read-only\""));
    assert!(!guarded.contains("model_provider"));

    options.own_credential = false;
    options.permission = PermissionLevel::Autonomous;
    options.model = Some("explicit-model".into());
    config.managed_base_url = "http://127.0.0.1:9091///".into();
    let managed = render_config(&options, &config).unwrap();
    assert!(managed.contains("model = \"explicit-model\"\n"));
    assert!(managed.contains("approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\""));
    assert!(managed.contains("base_url = \"http://127.0.0.1:9091\"\n"));
    assert!(managed.contains("wire_api = \"responses\"\n"));
}
