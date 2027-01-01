//! Build the exact compare-and-swap request and classify its supervisor receipt.

use super::super::managed_context_policy::managed_instruction_write_matches;
use super::{replace_managed_prefix, GuidanceRefusal};
use base64::Engine as _;
use cma_runtime_wire::{
    agent_filesystem::{AgentFileWriteReceipt, AgentFileWriteRequest},
    runtime_status::RuntimeStatus,
};
use sha2::{Digest as _, Sha256};
use std::borrow::Cow;

pub struct PreparedGuidance {
    pub request: AgentFileWriteRequest,
    pub sha256: String,
    pub bytes: u64,
}

// formal: blocked — Encode the newly prepared guidance only when the original changes. | UTF-8 data, Wire file request and SHA-256 library | Build one owner access request bound to the observed runtime and the original file digest. | managed_context_relocation::guidance_plan_preserves_the_original_file_and_runtime_fence
pub fn prepare_guidance(
    original: &str,
    guidance: &str,
    previous: &[String],
    status: Cow<'_, RuntimeStatus>,
    path: &str,
    expected_sha256: impl FnOnce() -> String,
) -> Result<Option<PreparedGuidance>, GuidanceRefusal> {
    let Some(updated) = replace_managed_prefix(original, guidance, previous)? else {
        return Ok(None);
    };
    let sha256 = format!("{:x}", Sha256::digest(updated.as_bytes()));
    let (sandbox_id, runtime_generation, boot_id) = match status {
        Cow::Owned(status) => (status.sandbox_id, status.generation, status.boot_id),
        Cow::Borrowed(status) => (
            status.sandbox_id.clone(),
            status.generation,
            status.boot_id.clone(),
        ),
    };
    Ok(Some(PreparedGuidance {
        bytes: updated.len() as u64,
        sha256,
        request: AgentFileWriteRequest {
            owner_access: true,
            protected_paths: Vec::new(),
            sandbox_id,
            runtime_generation,
            boot_id,
            path: path.to_owned(),
            expected_sha256: Some(expected_sha256()),
            content_base64: base64::engine::general_purpose::STANDARD.encode(updated.as_bytes()),
            directory: false,
        },
    }))
}

// formal: blocked — Compare the returned file coordinates before accepting the write. | Borrowed wire receipt | The exact path, digest and written byte count must all match. | managed_context_relocation::guidance_plan_preserves_the_original_file_and_runtime_fence
pub fn guidance_written(
    receipt: &AgentFileWriteReceipt,
    path: &str,
    sha256: &str,
    bytes: u64,
) -> bool {
    let path = receipt.path == path;
    let digest = path.then(|| receipt.sha256 == sha256);
    let bytes = digest
        .filter(|same| *same)
        .map(|_| receipt.size_bytes == bytes);
    managed_instruction_write_matches(path, digest, bytes)
}
