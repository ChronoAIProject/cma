//! Read-only evidence for a qualified retained idle bootstrap.

use k8s_openapi::api::core::v1::ContainerStatus;
use serde::de::DeserializeOwned;

use super::idle_bootstrap_policy::{
    idle_bootstrap_container_id, idle_bootstrap_proof, idle_bootstrap_state, idle_bootstrap_status,
};

pub use super::idle_bootstrap_policy::idle_bootstrap_image;
pub const IDLE_BOOTSTRAP_SCRIPT: &str = include_str!("idle_bootstrap.py");

// formal: blocked — Admit the exact Kubernetes status before allowing read-only bootstrap inspection. | Kubernetes ContainerStatus | Forward the original timestamps, reasons, exit code and restart count. Validate the captured container ID only for the accepted observation. | idle_bootstrap::idle_bootstrap_checks_the_original_runtime_state
pub fn idle_bootstrap_container(
    container: &ContainerStatus,
) -> Result<Option<(&str, i32)>, &'static str> {
    let Some(state) = &container.state else {
        return Ok(None);
    };
    let last_exit = container
        .last_state
        .as_ref()
        .and_then(|state| state.terminated.as_ref());
    if !idle_bootstrap_state(
        state
            .running
            .as_ref()
            .is_some_and(|running| running.started_at.is_some()),
        state.waiting.is_some(),
        state.terminated.is_some(),
        container.restart_count,
        last_exit.map(|exit| {
            (
                exit.reason.as_deref(),
                exit.exit_code,
                exit.finished_at.is_some(),
            )
        }),
    ) {
        return Ok(None);
    }
    let id = container
        .container_id
        .as_deref()
        .filter(|id| idle_bootstrap_container_id(id.len()))
        .ok_or("idle runtime container identity is absent")?;
    Ok(Some((id, container.restart_count)))
}

// formal: blocked — Decode the same idle process proof from the read-only response. | Serde JSON and original receipt type | Decode only after the exact idle tag. Validate the actual receipt fields and preserve the boundary error. | idle_bootstrap::idle_bootstrap_checks_the_received_process_evidence
pub fn decode_idle_bootstrap<P: DeserializeOwned>(
    output: &[u8],
    fields: impl FnOnce(&P) -> (u32, u64, &str, &[u8]),
) -> Result<Option<P>, &'static str> {
    let value: serde_json::Value = serde_json::from_slice(output)
        .map_err(|_| "idle bootstrap inspection returned invalid evidence")?;
    if !idle_bootstrap_status(value["status"].as_str()) {
        return Ok(None);
    }
    let proof: P = serde_json::from_value(value["proof"].clone())
        .map_err(|_| "idle bootstrap process proof is incomplete")?;
    let (version, ticks, binary, process) = fields(&proof);
    if !idle_bootstrap_proof(version, ticks, binary, process) {
        return Err("idle bootstrap process proof is invalid");
    }
    Ok(Some(proof))
}

#[cfg(test)]
mod tests {
    #[test]
    fn idle_bootstrap_requires_complete_process_descriptor_and_thread_proof() {
        let output = std::process::Command::new("python3")
            .arg("-B")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/src/agent_sandbox/idle_bootstrap_tests.py"
            ))
            .output()
            .expect("Python is required for pinned runtime inspection tests");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
