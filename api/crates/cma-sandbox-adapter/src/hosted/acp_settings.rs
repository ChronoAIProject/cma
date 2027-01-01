use cma_runtime_wire::agent::{PermissionLevel, ReasoningEffort};

#[derive(serde::Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum SettingsRequest<'a> {
    List {
        cursor: Option<&'a str>,
    },
    Support {
        action: &'static str,
    },
    Model {
        session_id: &'a str,
        model_id: ModelChoice<'a>,
    },
    Effort {
        session_id: &'a str,
        config_id: &'static str,
        value: &'static str,
    },
    Mode {
        session_id: &'a str,
        mode_id: &'static str,
    },
    Instructions {
        action: &'static str,
        session_id: &'a str,
        system_prompt: &'a str,
    },
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RetainedInstructions<'a> {
    pub session_id: &'a str,
    pub cwd: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_directories: Option<&'a serde_json::Value>,
}

#[derive(serde::Serialize)]
pub struct ReloadInstructions<'a> {
    #[serde(flatten)]
    pub session: &'a serde_json::Value,
    #[serde(rename = "mcpServers")]
    pub tools: &'a serde_json::Value,
}

pub struct ModelChoice<'a>(pub &'a str, pub ReasoningEffort);

impl std::fmt::Display for ModelChoice<'_> {
    // formal: no decision — Preserve the original settings projection or storage operation in fmt.
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}[{}]", self.0, self.1.as_str())
    }
}

impl serde::Serialize for ModelChoice<'_> {
    // formal: no decision — Preserve the original settings projection or storage operation in serialize.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        // The sizing serializer counts formatting growth before to_value can
        // create the combined model identifier.
        serializer.collect_str(self)
    }
}

// formal: no decision — Project each permission tag to its ACP identifier.
pub fn permission_mode(permission: PermissionLevel) -> &'static str {
    match permission {
        PermissionLevel::Guarded => "read-only",
        PermissionLevel::Autonomous => "agent-full-access",
    }
}

// formal: blocked — Evaluate trim and control checks on the actual UTF-8 model. | Rust Unicode tables | Preserve nonempty spelling and the 256-byte ceiling before any provider call. | settings_model_shape
pub fn model_allowed(model: &str) -> bool {
    !(model.is_empty()
        || model.len() > 256
        || model.trim() != model
        || model.chars().any(char::is_control))
}

// formal: blocked — Count bytes and inspect the exact supplied prompt. | UTF-8 bytes | Never consult native support with an oversized or NUL-containing instruction. | settings_model_shape
pub fn prompt_allowed(prompt: &str) -> bool {
    prompt.len() <= 32 * 1024 && !prompt.contains('\0')
}

// formal: blocked — Require the literal true, exact client session and the original admitted instruction digest. | Serde Value and retained response | Compare the echoed digest under the same session and reject missing or untyped fields. | instruction_update_requires_exact_native_thread_and_content_acknowledgement
pub fn confirmed(answer: &serde_json::Value, session: &str, expected: &str) -> bool {
    !(answer.get("applied").and_then(serde_json::Value::as_bool) != Some(true)
        || answer.get("sessionId").and_then(serde_json::Value::as_str) != Some(session)
        || answer.get("sha256").and_then(serde_json::Value::as_str) != Some(expected))
}
