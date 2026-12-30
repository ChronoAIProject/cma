use serde::{Deserialize, Serialize};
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
    pub fn valid_paths(&self) -> bool {
        let source_parent = self.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        let (destination_parent, name) = self
            .new_path
            .rsplit_once('/')
            .unwrap_or(("", &self.new_path));
        !self.path.is_empty()
            && valid_path(&self.path)
            && valid_path(&self.new_path)
            && self.path.split('/').all(|part| !matches!(part, "" | "."))
            && self
                .new_path
                .split('/')
                .all(|part| !matches!(part, "" | "."))
            && source_parent == destination_parent
            && self.path != self.new_path
            && !name.trim().is_empty()
            && name.len() <= 255
            && !name.chars().any(char::is_control)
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

pub fn valid_identity(sandbox_id: &str, generation: u64, boot_id: &str) -> bool {
    !sandbox_id.is_empty()
        && sandbox_id.len() <= 256
        && !sandbox_id.chars().any(char::is_control)
        && generation != 0
        && boot_id.len() == 32
        && boot_id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn valid_path(path: &str) -> bool {
    if path.len() > 1_024 || path.contains('\0') || path.contains('\\') {
        return false;
    }
    if path.is_empty() {
        return true;
    }
    let p = std::path::Path::new(path);
    !p.is_absolute()
        && p.components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        && p.to_string_lossy() == path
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
