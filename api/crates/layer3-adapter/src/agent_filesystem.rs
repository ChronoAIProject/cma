//! Safe file-management requests for the retained runtime home.
//!
//! Paths are always relative to the runtime's mounted home.  The runtime
//! validates and confines them before touching the filesystem; this module is
//! only the typed contract between layer 2/3 and the supervisor.
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::{AdapterError, Result};

pub use cma_runtime_wire::agent_filesystem::{
    valid_identity, valid_path, AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileEntry,
    AgentFileKind, AgentFileListReceipt, AgentFileListRequest, AgentFileReadRequest,
    AgentFileRenameReceipt, AgentFileRenameRequest, AgentFileWriteReceipt, MAX_AGENT_FILE_BYTES,
    MAX_AGENT_FILE_ENTRIES,
};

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

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(default)]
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
mod tests {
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
