use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("browser_input_spec.rs");
mod command_fields;
mod status_fields;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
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
    // formal: blocked — Write the fixed redacted input diagnostic. | formatting | std::fmt owns the diagnostic write. | browser_command::browser_diagnostics_do_not_expose_payloads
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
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
    // formal: blocked — Render only the Agent slot, command and operation identity. | formatting | std::fmt owns the diagnostic write. | browser_command::browser_diagnostics_do_not_expose_payloads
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
    // formal: core — Enforce actor, client and UUID syntax and the exact required fields for each command. | UUID boundary | The unchanged request supplies all fields to the checked command rule. UUID parsing is delegated to uuid. | browser_control::status_fields::request_fields_valid
    pub fn valid(&self) -> bool {
        status_fields::request_fields_valid(self)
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
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum BrowserControlState {
    Agent,
    User,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct BrowserControlAudit {
    pub revision: u64,
    pub kind: String,
    pub actor: String,
    pub client_id: String,
    pub operation_id: Option<String>,
    pub at: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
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
    // formal: blocked — Render only the control state and revision. | formatting | std::fmt owns the diagnostic write. | browser_command::browser_diagnostics_do_not_expose_payloads
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("BrowserControlStatus")
            .field("state", &self.state)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl BrowserControlStatus {
    // formal: core — Require lease fields and a bounded strictly ordered audit with valid revisions, identifiers and kinds. | UUID boundary | Validate the unchanged status and all audit entries, then ask uuid to parse the supplied opaque identifiers. | browser_control::status_fields::status_fields_valid
    pub fn valid(&self) -> bool {
        status_fields::status_fields_valid(self)
            && self
                .lease_token
                .as_ref()
                .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            && self.audit.iter().all(|event| {
                event
                    .operation_id
                    .as_ref()
                    .is_none_or(|value| uuid::Uuid::parse_str(value).is_ok())
            })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct BrowserControlReceipt {
    pub agent_id: crate::AgentSlot,
    pub boot_id: String,
    pub context_id: String,
    pub control: BrowserControlStatus,
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserControlCommand { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserControlCommand { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserInput { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserInput { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserControlRequest { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserControlRequest { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserControlState { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserControlState { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserControlAudit { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserControlAudit { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserControlStatus { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserControlStatus { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for BrowserControlReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for BrowserControlReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
