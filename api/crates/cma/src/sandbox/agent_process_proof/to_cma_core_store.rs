//! Definitions that move to `cma-core-store`.

use super::*;

pub(crate) fn stop_matches_runtime(stop: &AgentStopReceipt, sandbox: &Sandbox) -> bool {
    sandbox.id == stop.runtime.sandbox_id
        && sandbox.runtime.as_ref().is_some_and(|binding| {
            binding.provision_generation == Some(stop.runtime.generation)
                && binding.boot_id.as_deref() == Some(stop.runtime.boot_id.as_str())
        })
        && sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .and_then(|attachment| attachment.identity().ok())
            .as_deref()
            == Some(stop.runtime.home_identity.as_str())
}
