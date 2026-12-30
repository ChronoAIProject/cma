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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileReadRequest {
    /// Determined by resource authorization; never accepted from a public request.
    pub owner_access: bool,
    /// Provider credential/control paths, relative to /home, supplied by the adapter.
    pub protected_paths: Vec<String>,
    pub sandbox_id: String,
    pub runtime_generation: u64,
    pub boot_id: String,
    /// When supplied, the Runtime proves this mounted home is ready in the read itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    // formal: blocked — Require distinct raw sibling paths and a nonblank destination leaf of at most 255 UTF-8 bytes without control scalars. | filesystem projections | The last slash and leaf checks are proved. Feeding the exact Rust string slices and platform paths into the core remains open.
    pub fn valid_paths(&self) -> bool {
        let source_parent = match file_values::last_file_slash(self.path.as_bytes()) {
            Some(index) => &self.path[..index],
            None => "",
        };
        let (destination_parent, name) =
            match file_values::last_file_slash(self.new_path.as_bytes()) {
                Some(index) => (&self.new_path[..index], &self.new_path[index + 1..]),
                None => ("", self.new_path.as_str()),
            };
        file_values::rename_value(
            &self.path,
            &self.new_path,
            (source_parent, destination_parent),
            name,
            || valid_path(&self.path) && valid_path(&self.new_path),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentFileRenameReceipt {
    pub path: String,
    pub new_path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
