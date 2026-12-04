//! Provider-neutral Event Worker Profiles.

use std::collections::BTreeMap;

use ring::digest::{digest, SHA256};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::{Host, Url};

use crate::{ids::ProviderSlug, require_string, require_trimmed_string, ValidationError};

pub const PROFILE_SCHEMA_VERSION: u16 = 1;
pub const MAX_PROFILE_NAME_BYTES: usize = 80;
pub const MAX_PROFILE_DESCRIPTION_BYTES: usize = 2_000;
pub const MAX_OWNER_SUBJECT_BYTES: usize = 512;
pub const MAX_MODEL_IDENTIFIER_BYTES: usize = 512;
pub const MAX_SERVICE_SCOPE: usize = 64;
pub const MAX_SERVICE_SCOPE_BYTES: usize = 512;
pub const MAX_SKILLS: usize = 32;
pub const MAX_SKILL_ID_BYTES: usize = 64;
pub const MAX_SKILL_VERSION_BYTES: usize = 128;
pub const MAX_SYSTEM_PROMPT_BYTES: usize = 32 * 1_024;
pub const MAX_MCP_SERVERS: usize = 8;
pub const MAX_ENVIRONMENT_BYTES: usize = 64 * 1_024;
const MAX_MCP_URL_BYTES: usize = 4_096;

/// Whether `value` satisfies the runtime-safe Skill ID grammar
/// (`^[A-Za-z0-9_-]{1,64}$`), matching the sandbox resolver's `safe_skill_id`.
pub fn is_safe_skill_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_SKILL_ID_BYTES
        && !value.starts_with('.')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn require_safe_skill_id(value: &str, pointer: &str) -> Result<(), ValidationError> {
    require_string(value, pointer, 1, MAX_SKILL_ID_BYTES)?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(ValidationError::new(
            pointer,
            "must not be empty or whitespace-only",
        ));
    }
    if trimmed.len() != value.len() {
        return Err(ValidationError::new(
            pointer,
            "must not have leading or trailing whitespace",
        ));
    }
    if !is_safe_skill_id(value) {
        return Err(ValidationError::new(
            pointer,
            "must contain 1..=64 ASCII letters, digits, '_' or '-'",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum NyxIdIdentityKind {
    Human,
    ServiceAccount,
    AgentKey,
    Organization,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct NyxIdIdentity {
    pub kind: NyxIdIdentityKind,
    pub subject: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ModelAccess {
    Managed,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ApiType {
    Responses,
    ChatCompletions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ThinkingEffort {
    Minimal,
    Low,
    Medium,
    High,
    VeryHigh,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    pub access: ModelAccess,
    pub service: String,
    pub api_type: ApiType,
    pub model: String,
    pub thinking_effort: ThinkingEffort,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum ActionMode {
    Guarded,
    Autonomous,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct PermissionConfig {
    pub action_mode: ActionMode,
    #[serde(default)]
    pub service_scope: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum SkillSource {
    Ornn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct SkillRef {
    pub source: SkillSource,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case", tag = "type", deny_unknown_fields)]
pub enum McpAuth {
    None {},
    NyxidService { slug: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct McpServerRef {
    pub url: String,
    pub auth: McpAuth,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ContextConfig {
    #[serde(default)]
    pub skills: Vec<SkillRef>,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct EventWorkerProfile {
    pub schema_version: u16,
    /// Binding message queue lifetime; omitted uses 300 seconds, maximum 86400.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = u32, required = false, minimum = 1, maximum = 86400))]
    pub queue_lifetime_seconds: Option<u32>,
    pub metadata: ProfileMetadata,
    pub model: ModelConfig,
    pub permission: PermissionConfig,
    pub context: ContextConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(deny_unknown_fields)]
pub struct ProfileMetadata {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub owner: NyxIdIdentity,
    pub provider: ProviderSlug,
}

impl EventWorkerProfile {
    /// Validate a profile submitted for channel creation, update, or publication.
    pub fn validate(&self) -> Result<(), ValidationError> {
        self.validate_retained()?;
        for (index, server) in self.context.mcp_servers.iter().enumerate() {
            if !is_absolute_https_mcp_url(&server.url) {
                return Err(ValidationError::new(
                    format!("/context/mcp_servers/{index}/url"),
                    "must be an absolute HTTPS URL with a valid host",
                ));
            }
        }
        Ok(())
    }

    /// Check snapshots already admitted under the original profile contract.
    /// They must remain readable so owners can replace an invalid endpoint.
    pub(crate) fn validate_retained(&self) -> Result<(), ValidationError> {
        if self
            .queue_lifetime_seconds
            .is_some_and(|seconds| !(1..=86400).contains(&seconds))
        {
            return Err(ValidationError::new(
                "/queue_lifetime_seconds",
                "must be between 1 and 86400",
            ));
        }
        if self.schema_version != PROFILE_SCHEMA_VERSION {
            return Err(ValidationError::new(
                "/schema_version",
                "unsupported schema version",
            ));
        }
        require_trimmed_string(
            &self.metadata.name,
            "/metadata/name",
            MAX_PROFILE_NAME_BYTES,
        )?;
        require_string(
            &self.metadata.description,
            "/metadata/description",
            0,
            MAX_PROFILE_DESCRIPTION_BYTES,
        )?;
        require_trimmed_string(
            &self.metadata.owner.subject,
            "/metadata/owner/subject",
            MAX_OWNER_SUBJECT_BYTES,
        )?;
        require_trimmed_string(
            &self.model.service,
            "/model/service",
            MAX_MODEL_IDENTIFIER_BYTES,
        )?;
        require_trimmed_string(
            &self.model.model,
            "/model/model",
            MAX_MODEL_IDENTIFIER_BYTES,
        )?;
        if self.permission.service_scope.len() > MAX_SERVICE_SCOPE {
            return Err(ValidationError::new(
                "/permission/service_scope",
                "too many services",
            ));
        }
        for (index, service) in self.permission.service_scope.iter().enumerate() {
            require_trimmed_string(
                service,
                &format!("/permission/service_scope/{index}"),
                MAX_SERVICE_SCOPE_BYTES,
            )?;
        }
        if self.context.skills.len() > MAX_SKILLS {
            return Err(ValidationError::new("/context/skills", "too many skills"));
        }
        for (index, skill) in self.context.skills.iter().enumerate() {
            require_safe_skill_id(&skill.id, &format!("/context/skills/{index}/id"))?;
            if let Some(version) = &skill.version {
                require_trimmed_string(
                    version,
                    &format!("/context/skills/{index}/version"),
                    MAX_SKILL_VERSION_BYTES,
                )?;
            }
        }
        require_string(
            &self.context.system_prompt,
            "/context/system_prompt",
            0,
            MAX_SYSTEM_PROMPT_BYTES,
        )?;
        if self.context.mcp_servers.len() > MAX_MCP_SERVERS {
            return Err(ValidationError::new(
                "/context/mcp_servers",
                "too many MCP servers",
            ));
        }
        for (index, server) in self.context.mcp_servers.iter().enumerate() {
            require_string(
                &server.url,
                &format!("/context/mcp_servers/{index}/url"),
                1,
                MAX_MCP_URL_BYTES,
            )?;
            if !server.url.starts_with("https://") {
                return Err(ValidationError::new(
                    format!("/context/mcp_servers/{index}/url"),
                    "must use https",
                ));
            }
        }
        if let Some(environment) = &self.environment {
            let bytes = serde_json::to_vec(environment).map_err(|error| {
                ValidationError::new("/environment", format!("cannot encode: {error}"))
            })?;
            if bytes.len() > MAX_ENVIRONMENT_BYTES {
                return Err(ValidationError::new(
                    "/environment",
                    "serialized value is too large",
                ));
            }
        }
        Ok(())
    }

    /// Hash the canonical profile JSON with SHA-256.
    pub fn digest(&self) -> String {
        let value = serde_json::to_value(self).expect("profile snapshot is JSON serializable");
        let bytes = digest(&SHA256, canonical_json(value).as_bytes());
        format!("sha256:{}", hex(bytes.as_ref()))
    }
}

fn is_absolute_https_mcp_url(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    // The URL parser can repair missing authorities and strip whitespace.
    // Check the supplied form before relying on its normalized host.
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty()
        || authority.starts_with('@')
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control() || matches!(ch, '\\' | '\u{feff}'))
    {
        return false;
    }
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    match url.host() {
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => true,
        Some(Host::Domain(domain)) => {
            let domain = domain.strip_suffix('.').unwrap_or(domain);
            domain.len() <= 253 && domain.split('.').all(is_mcp_domain_label)
        }
        None => false,
    }
}

fn is_mcp_domain_label(label: &str) -> bool {
    let bytes = label.as_bytes();
    bytes.len() <= 63
        && bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes.last().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Serialize JSON with recursively sorted object keys and stable array order.
pub fn canonical_json(value: Value) -> String {
    fn sort(value: Value) -> Value {
        match value {
            Value::Object(object) => {
                let sorted = object
                    .into_iter()
                    .map(|(key, value)| (key, sort(value)))
                    .collect::<BTreeMap<_, _>>();
                Value::Object(sorted.into_iter().collect::<Map<_, _>>())
            }
            Value::Array(values) => Value::Array(values.into_iter().map(sort).collect()),
            other => other,
        }
    }
    serde_json::to_string(&sort(value)).expect("JSON values serialize infallibly")
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| {
            [
                HEX[(byte >> 4) as usize] as char,
                HEX[(byte & 0xf) as usize] as char,
            ]
        })
        .collect()
}

/// Compatibility name for clients compiled against the original v1 SDK.
pub type AgentProfileSnapshot = EventWorkerProfile;
