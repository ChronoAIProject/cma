use sha2::{Digest as _, Sha256};
const PERMISSION_ID_DOMAIN: &[u8] = b"chrono-hosted-permission-v1\0";
// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
pub fn permission_id(locator: &crate::PermissionLocator) -> String {
    let mut digest = Sha256::new();
    digest.update(PERMISSION_ID_DOMAIN);
    digest.update(locator.as_str().as_bytes());
    hex(&digest.finalize())
}
// formal: blocked — Encode the exact domain, field order, lengths and tags used by this wire digest. | wire encoding | Encoding, arithmetic and the library digest boundary have no complete checked contract.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

use agent_client_protocol_schema::v1::{PermissionOption, PermissionOptionKind};
use serde::{Deserialize, Serialize};

pub const PERMISSION_LOCATOR_VERSION: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoredPermissionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

impl StoredPermissionKind {
    fn from_option(kind: PermissionOptionKind) -> Option<Self> {
        match kind {
            PermissionOptionKind::AllowOnce => Some(Self::AllowOnce),
            PermissionOptionKind::AllowAlways => Some(Self::AllowAlways),
            PermissionOptionKind::RejectOnce => Some(Self::RejectOnce),
            PermissionOptionKind::RejectAlways => Some(Self::RejectAlways),
            _ => None,
        }
    }
}

impl From<StoredPermissionKind> for PermissionOptionKind {
    fn from(kind: StoredPermissionKind) -> Self {
        match kind {
            StoredPermissionKind::AllowOnce => Self::AllowOnce,
            StoredPermissionKind::AllowAlways => Self::AllowAlways,
            StoredPermissionKind::RejectOnce => Self::RejectOnce,
            StoredPermissionKind::RejectAlways => Self::RejectAlways,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredPermissionOption {
    pub id: String,
    pub kind: StoredPermissionKind,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostedPermissionLocator {
    pub version: u8,
    pub session: String,
    pub call: serde_json::Value,
    pub options: Vec<StoredPermissionOption>,
}

pub fn permission_locator(
    session: &str,
    call: &serde_json::Value,
    options: &[PermissionOption],
) -> crate::PermissionLocator {
    let locator = HostedPermissionLocator {
        version: PERMISSION_LOCATOR_VERSION,
        session: session.to_string(),
        call: call.clone(),
        options: options
            .iter()
            .filter_map(|option| {
                Some(StoredPermissionOption {
                    id: option.option_id.0.to_string(),
                    kind: StoredPermissionKind::from_option(option.kind)?,
                })
            })
            .collect(),
    };
    crate::PermissionLocator::new(
        serde_json::to_string(&locator).expect("permission locator is serializable"),
    )
}

use serde_json::Value;

pub const MAX_CALL_BYTES: usize = 256;

// Kept for disabled attachments and the independent restored-locator path.
pub fn valid_call(call: &Value) -> bool {
    matches!(call, Value::String(_) | Value::Number(_)) && call.to_string().len() <= MAX_CALL_BYTES
}

/// Derive the same permission identity used by the ACP bridge and durable replies.
/// Runtime observations use this contract rather than inventing an approval ID.
pub fn observed_permission_id(
    request: &agent_client_protocol_schema::v1::RequestPermissionRequest,
    call: &serde_json::Value,
) -> Option<String> {
    if !valid_call(call)
        || super::permission_state::validate(&request.options).is_err()
        || request.options.is_empty()
        || request.options.iter().any(|option| {
            !matches!(
                option.kind,
                PermissionOptionKind::AllowOnce
                    | PermissionOptionKind::AllowAlways
                    | PermissionOptionKind::RejectOnce
                    | PermissionOptionKind::RejectAlways
            )
        })
    {
        return None;
    }
    Some(permission_id(&permission_locator(
        request.session_id.0.as_ref(),
        call,
        &request.options,
    )))
}
