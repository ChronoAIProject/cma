use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_input_spec.rs");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserControlCommand {
    Status,
    Acquire,
    Input,
    Renew,
    Return,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum BrowserInput {
    Click { x: u16, y: u16 },
    Text { text: String },
    Key { key: String },
}

impl std::fmt::Debug for BrowserInput {
    // formal: no decision — Render the fixed redacted diagnostic string.
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str("BrowserInput([redacted])")
    }
}

impl BrowserInput {
    // Rule — Accept only in-frame clicks, exact key names, or nonempty text within both encoding limits.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == browser_input_valid_rule(self)))]
    pub fn valid(&self) -> bool {
        match self {
            Self::Click { x, y } => *x < 1280 && *y < 720,
            Self::Text { text } => {
                let text = text.as_str();
                let byte_len = text.as_bytes().len();
                if byte_len == 0 || byte_len > 4096 {
                    return false;
                }

                let mut units = 0usize;
                let mut scalars = text.chars();
                #[cfg_attr(verus_keep_ghost, verus_spec(
                    invariant
                        1 <= byte_len <= 4096,
                        browser_input_text_allowed(text@) == browser_input_valid_rule(self),
                        byte_len == encode_utf8(text@).len(),
                        text@.len() <= byte_len,
                        browser_input_counted_prefix(
                            text@,
                            vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
                            units,
                        ),
                    decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
                ))]
                loop {
                    let Some(scalar) = scalars.next() else {
                        return units <= 1024;
                    };
                    // Supplementary Unicode scalars use a UTF-16 surrogate pair.
                    units += if scalar > '\u{ffff}' { 2 } else { 1 };
                }
            }
            Self::Key { key } => {
                let key = key.as_str();
                key == "Backspace"
                    || key == "Tab"
                    || key == "Enter"
                    || key == "Escape"
                    || key == "Home"
                    || key == "End"
                    || key == "ArrowLeft"
                    || key == "ArrowUp"
                    || key == "ArrowRight"
                    || key == "ArrowDown"
                    || key == "Delete"
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct BrowserControlRequest {
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    pub agent_id: crate::AgentSlot,
    pub context_id: Option<String>,
    pub actor: String,
    pub client_id: String,
    pub command: BrowserControlCommand,
    pub operation_id: Option<String>,
    pub expected_revision: Option<u64>,
    pub lease_token: Option<String>,
    pub input: Option<BrowserInput>,
}

impl std::fmt::Debug for BrowserControlRequest {
    // formal: no decision — Render the documented diagnostic fields and redact the rest.
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("BrowserControlRequest")
            .field("agent_id", &self.agent_id)
            .field("command", &self.command)
            .field("operation_id", &self.operation_id)
            .finish_non_exhaustive()
    }
}

impl BrowserControlRequest {
    // formal: blocked — Enforce actor, client and UUID syntax and the exact required fields for each command. | library conversion | The UUID projections and command admission matrix are unproved.
    pub fn valid(&self) -> bool {
        let identifier = |value: &str| {
            !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        };
        identifier(&self.actor)
            && identifier(&self.client_id)
            && self.client_id.len() <= 64
            && self
                .context_id
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            && self
                .operation_id
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            && self
                .lease_token
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            && if self.command == BrowserControlCommand::Status {
                self.input.is_none()
                    && self.lease_token.is_none()
                    && self.expected_revision.is_none()
            } else {
                self.context_id.is_some()
                    && self.operation_id.is_some()
                    && self.expected_revision.is_some()
                    && (self.command == BrowserControlCommand::Acquire
                        || self.lease_token.is_some())
                    && if self.command == BrowserControlCommand::Input {
                        self.input.as_ref().is_some_and(BrowserInput::valid)
                    } else {
                        self.input.is_none()
                    }
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserControlState {
    Agent,
    User,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserControlAudit {
    pub revision: u64,
    pub kind: String,
    pub actor: String,
    pub client_id: String,
    pub operation_id: Option<String>,
    pub at: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserControlStatus {
    pub state: BrowserControlState,
    pub revision: u64,
    pub client_id: Option<String>,
    pub lease_token: Option<String>,
    pub expires_at: Option<String>,
    pub lease_duration_ms: u32,
    pub operation_id: Option<String>,
    pub operation_revision: Option<u64>,
    pub audit: Vec<BrowserControlAudit>,
    pub audit_truncated_before: Option<u64>,
}

impl std::fmt::Debug for BrowserControlStatus {
    // formal: no decision — Render the documented diagnostic fields and redact the rest.
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("BrowserControlStatus")
            .field("state", &self.state)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl BrowserControlStatus {
    // formal: blocked — Require lease fields and a bounded strictly ordered audit with valid revisions, identifiers and kinds. | library conversion | Status combinations, UUID checks and audit ordering are unproved.
    pub fn valid(&self) -> bool {
        self.lease_duration_ms == 15000
            && self.audit.len() <= 128
            && self
                .lease_token
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            && self
                .client_id
                .as_ref()
                .is_none_or(|value| value.len() <= 64)
            && self
                .expires_at
                .as_ref()
                .is_none_or(|value| value.len() <= 32)
            && (self.state != BrowserControlState::User
                || (self.client_id.is_some() && self.expires_at.is_some()))
            && self.audit.iter().all(|event| {
                event.revision <= self.revision
                    && matches!(
                        event.kind.as_str(),
                        "acquired" | "input" | "returned" | "renewed" | "expired" | "unknown"
                    )
                    && event.actor.len() <= 128
                    && event.client_id.len() <= 64
                    && event.at.len() <= 32
                    && event
                        .operation_id
                        .as_ref()
                        .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            })
            && self
                .audit
                .windows(2)
                .all(|events| events[0].revision < events[1].revision)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserControlReceipt {
    pub agent_id: crate::AgentSlot,
    pub boot_id: String,
    pub context_id: String,
    pub control: BrowserControlStatus,
}
