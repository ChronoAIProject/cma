use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "mode",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum SandboxAdmissionName {
    Exact(String),
    Allocate(String),
}

impl SandboxAdmissionName {
    // formal: no decision — Borrow the original exact name or allocation base.
    pub fn value(&self) -> &str {
        match self {
            Self::Exact(value) | Self::Allocate(value) => value,
        }
    }
}

/// An explicit Sandbox name failed the original admission checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidSandboxName;

const MAX_SANDBOX_NAME_BYTES: usize = 64;

// formal: open — Prove original byte length, Unicode nonblank, NUL exclusion and exact retained text. | explicit_sandbox_name_rule
pub fn exact_name(name: String) -> Result<String, InvalidSandboxName> {
    if name.trim().is_empty() || name.len() > MAX_SANDBOX_NAME_BYTES || name.contains('\0') {
        Err(InvalidSandboxName)
    } else {
        Ok(name)
    }
}

// formal: open — Prove the exact explicit or profile-derived selection. | requested_sandbox_name_rule
pub fn requested_name(
    name: Option<String>,
    profile_name: &str,
) -> Result<SandboxAdmissionName, InvalidSandboxName> {
    match name {
        Some(name) => exact_name(name).map(SandboxAdmissionName::Exact),
        None => Ok(SandboxAdmissionName::Allocate(derived_name(profile_name))),
    }
}

// formal: open — Prove Unicode edge trim and the longest complete UTF-8 prefix. | derived_sandbox_name_rule
fn derived_name(profile_name: &str) -> String {
    let trimmed = profile_name.trim();
    let mut end = trimmed.len().min(MAX_SANDBOX_NAME_BYTES);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].to_string()
}
