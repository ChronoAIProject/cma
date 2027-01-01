use serde::{Deserialize, Serialize};

mod file_values;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_filesystem_spec.rs");

pub const MAX_AGENT_FILE_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_AGENT_FILE_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentFileKind {
    File,
    Directory,
    Symlink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileEntry {
    /// Normalized path relative to the mounted home; the root is the empty string.
    pub path: String,
    pub name: String,
    pub kind: AgentFileKind,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub hidden: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentFileListRequest {
    /// Determined by resource authorization; never accepted from a public request.
    pub owner_access: bool,
    /// Provider credential/control paths, relative to /home, supplied by the adapter.
    pub protected_paths: Vec<String>,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    /// Empty path addresses the mounted home root.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileListReceipt {
    pub path: String,
    pub entries: Vec<AgentFileEntry>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentFileReadRequest {
    /// Determined by resource authorization; never accepted from a public request.
    pub owner_access: bool,
    /// Provider credential/control paths, relative to /home, supplied by the adapter.
    pub protected_paths: Vec<String>,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    /// When supplied, the Runtime proves this mounted home is ready in the read itself.
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub home_identity: Option<String>,
    pub path: String,
    pub max_bytes: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileWriteReceipt {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentFileRenameRequest {
    /// Determined by resource authorization; never accepted from a public request.
    pub owner_access: bool,
    /// Provider credential/control paths, relative to /home, supplied by the adapter.
    pub protected_paths: Vec<String>,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    pub path: String,
    pub new_path: String,
}

impl AgentFileRenameRequest {
    // formal: core — Require distinct raw sibling paths and a nonblank destination leaf of at most 255 UTF-8 bytes without control scalars. | platform path projection | Supply the unchanged paths to the checked lexical core and observe the two platform path checks. | agent_filesystem::file_values::rename_value
    pub fn valid_paths(&self) -> bool {
        file_values::rename_value(&self.path, &self.new_path, || {
            valid_path(&self.path) && valid_path(&self.new_path)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileRenameReceipt {
    pub path: String,
    pub new_path: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentFileDeleteRequest {
    /// Determined by resource authorization; never accepted from a public request.
    pub owner_access: bool,
    /// Provider credential/control paths, relative to /home, supplied by the adapter.
    pub protected_paths: Vec<String>,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    pub path: String,
    pub recursive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileDeleteReceipt {
    pub path: String,
    pub deleted: bool,
}

// Rule — Require 1 to 256 UTF-8 Sandbox ID bytes without control scalars, a positive generation, and exactly 32 ASCII hexadecimal boot ID bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures result == file_identity_rule(sandbox_id@, generation, boot_id.spec_bytes()),
))]
pub fn valid_identity(sandbox_id: &str, generation: u64, boot_id: &str) -> bool {
    let sandbox = sandbox_id.as_bytes();
    !sandbox.is_empty()
        && sandbox.len() <= 256
        && file_values::control_free(sandbox_id)
        && generation != 0
        && {
            let boot = boot_id.as_bytes();
            boot.len() == 32
                && boot.iter().all(
                    #[cfg_attr(verus_keep_ghost, verus_spec(hex: bool => ensures hex == file_values::file_hex_byte(*byte)))]
                    |byte| {
                        byte.is_ascii_digit()
                            || (b'a'..=b'f').contains(byte)
                            || (b'A'..=b'F').contains(byte)
                    },
                )
        }
}

// formal: core — Accept the empty root or a relative path of at most 1024 UTF-8 bytes without NUL or backslash, with only normal platform components and unchanged text. | platform path projection | Apply the byte checks first and ask std Path for absolute status, component kinds and lossless spelling only for a permitted nonempty string. | agent_filesystem::file_values::path_value
pub fn valid_path(path: &str) -> bool {
    use file_values::PlatformPath;

    file_values::path_value(path.as_bytes(), || {
        let p = std::path::Path::new(path);
        if p.is_absolute() {
            return PlatformPath::Absolute;
        }
        if !p
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return PlatformPath::NonNormalComponent;
        }
        PlatformPath::RelativeNormal {
            unchanged: p.to_string_lossy() == path,
        }
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_contract_accepts_hidden_paths_and_rejects_escape_selectors() {
        for path in [
            "",
            ".codex/config.toml",
            "cma/project/文件.txt",
            "attachments/photo.png",
        ] {
            assert!(valid_path(path));
        }
        for path in [
            "/etc/passwd",
            "../outside",
            "cma/../../outside",
            "cma\\outside",
            "bad\0path",
            "./cma",
        ] {
            assert!(!valid_path(path), "{path}");
        }
    }
}

use base64::Engine as _;
use sha2::{Digest as _, Sha256};

use crate::{AdapterError, Result};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileReadReceipt {
    pub path: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub content_base64: String,
}

impl AgentFileReadReceipt {
    pub fn content(&self) -> Result<Vec<u8>> {
        if self.size_bytes > MAX_AGENT_FILE_BYTES
            || self.content_base64.len() as u64 > self.size_bytes.div_ceil(3) * 4
        {
            return Err(AdapterError::Rejected(
                "file response exceeds its size limit".into(),
            ));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.content_base64)
            .map_err(|_| AdapterError::Rejected("runtime returned invalid file encoding".into()))?;
        if bytes.len() as u64 != self.size_bytes
            || format!("{:x}", Sha256::digest(&bytes)) != self.sha256
        {
            return Err(AdapterError::Rejected(
                "runtime returned an invalid file digest".into(),
            ));
        }
        Ok(bytes)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentFileWriteRequest {
    /// Determined by resource authorization; never accepted from a public request.
    pub owner_access: bool,
    /// Provider credential/control paths, relative to /home, supplied by the adapter.
    pub protected_paths: Vec<String>,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    pub path: String,
    /// If supplied, the existing file must have this digest.  This protects
    /// the editor from overwriting a concurrent save.
    pub expected_sha256: Option<String>,
    pub content_base64: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub directory: bool,
}

impl AgentFileWriteRequest {
    pub fn content(&self) -> Result<Vec<u8>> {
        if self.content_base64.len() as u64 > MAX_AGENT_FILE_BYTES.div_ceil(3) * 4 {
            return Err(AdapterError::Rejected("file exceeds the size limit".into()));
        }
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&self.content_base64)
            .map_err(|_| AdapterError::Rejected("file content encoding is invalid".into()))?;
        if bytes.len() as u64 > MAX_AGENT_FILE_BYTES {
            return Err(AdapterError::Rejected("file exceeds the size limit".into()));
        }
        Ok(bytes)
    }
}

impl std::fmt::Debug for AgentFileReadReceipt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentFileReadReceipt")
            .field("path", &self.path)
            .field("size_bytes", &self.size_bytes)
            .field("sha256", &self.sha256)
            .finish_non_exhaustive()
    }
}
impl std::fmt::Debug for AgentFileWriteRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentFileWriteRequest")
            .field("path", &self.path)
            .field("runtime_generation", &self.runtime_generation)
            .field("directory", &self.directory)
            .field("encoded_bytes", &self.content_base64.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    #[test]
    fn a_small_read_rejects_oversized_encoded_content_before_decoding() {
        let receipt = AgentFileReadReceipt {
            path: "small".into(),
            size_bytes: 1,
            sha256: format!("{:x}", Sha256::digest(b"a")),
            content_base64: "!".repeat(1368),
        };
        assert!(
            matches!(receipt.content(), Err(AdapterError::Rejected(detail))
            if detail == "file response exceeds its size limit")
        );
    }
    #[test]
    fn file_content_is_bounded_verified_and_never_formatted_in_debug_output() {
        let bytes = b"private contents";
        let receipt = AgentFileReadReceipt {
            path: "secret".into(),
            size_bytes: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
            content_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        };
        assert_eq!(receipt.content().unwrap(), bytes);
        assert!(!format!("{receipt:?}").contains(&receipt.content_base64));
        let mut corrupt = receipt.clone();
        corrupt.size_bytes += 1;
        assert!(corrupt.content().is_err());
        corrupt.size_bytes = MAX_AGENT_FILE_BYTES + 1;
        assert!(corrupt.content().is_err());
    }
}
