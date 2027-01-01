//! Build and validate the wire request for the exact retained instructions file.

use std::borrow::Cow;

use cma_runtime_wire::{
    agent_filesystem::{AgentFileReadReceipt, AgentFileReadRequest},
    runtime_failure::WireValueError,
    runtime_status::RuntimeStatus,
};

pub const MAX_INSTRUCTIONS: usize = 32 * 1024;

// formal: blocked — Select the exact retained runtime and file for the owner read. | Typed wire request and owned fields | Pass the verified Sandbox, generation and boot unchanged with the bound path and instructions ceiling. | managed_context_relocation::instruction_read_uses_exact_runtime_and_file_limits
pub fn instruction_read(status: Cow<'_, RuntimeStatus>, path: String) -> AgentFileReadRequest {
    let (sandbox_id, runtime_generation, boot_id) = match status {
        Cow::Owned(status) => (status.sandbox_id, status.generation, status.boot_id),
        Cow::Borrowed(status) => (
            status.sandbox_id.clone(),
            status.generation,
            status.boot_id.clone(),
        ),
    };
    AgentFileReadRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id,
        runtime_generation,
        boot_id,
        home_identity: None,
        path,
        max_bytes: MAX_INSTRUCTIONS as u64,
    }
}

// formal: blocked — Decode the original supervisor file proof and compare the exact instructions. | Wire digest and encoding validation | A decoding or digest failure remains an error and equal verified bytes are the only success. | managed_context_relocation::instruction_read_uses_exact_runtime_and_file_limits
pub fn instruction_bytes_match(
    file: &AgentFileReadReceipt,
    expected: &str,
) -> Result<bool, WireValueError> {
    Ok(super::relocation_policy::same_instructions(
        &file.content()?,
        expected.as_bytes(),
    ))
}
