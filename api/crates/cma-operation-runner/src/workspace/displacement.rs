//! Choose the disposition of a CreateWorkspace pinned to a Runtime.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("displacement_spec.rs");

/// Identity shared by the stored pin, the parent binding and the verified predecessor.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkspaceRuntimePin<'a> {
    pub sandbox_id: &'a str,
    pub runtime_id: &'a str,
    pub generation: u64,
    pub boot_id: &'a str,
    pub home_identity: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceDisplacement {
    Continue,
    WaitForStop,
    SettleInterrupted,
}

/// Rule — Continue on the original Runtime or before the first pin. Settle a displaced pin only with exact stop evidence. Otherwise wait.
///
/// `stopped` comes from a qualified physical observation for the Sandbox. A missing
/// parent binding leaves `current` empty. The caller still fences the Workspace and
/// its exact operation in the terminal transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_displacement_rule(pinned, current, stopped, result)))]
pub fn workspace_displacement(
    pinned: Option<WorkspaceRuntimePin<'_>>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
) -> WorkspaceDisplacement {
    let Some(pinned) = pinned else {
        return WorkspaceDisplacement::Continue;
    };
    if let Some(current) = current {
        if pinned.sandbox_id == current.sandbox_id
            && pinned.runtime_id == current.runtime_id
            && pinned.generation == current.generation
            && pinned.boot_id == current.boot_id
            && pinned.home_identity == current.home_identity
        {
            return WorkspaceDisplacement::Continue;
        }
    }
    if let Some(stopped) = stopped {
        if pinned.sandbox_id == stopped.sandbox_id
            && pinned.runtime_id == stopped.runtime_id
            && pinned.generation == stopped.generation
            && pinned.boot_id == stopped.boot_id
            && pinned.home_identity == stopped.home_identity
        {
            return WorkspaceDisplacement::SettleInterrupted;
        }
    }
    WorkspaceDisplacement::WaitForStop
}

/// Rule — A fresh detached Runtime Resume needs a physical stop record when an initialization is pinned to its predecessor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_resume_stop_rule(resume, runtime_loss, evidence, pinned, result)))]
pub fn resume_needs_workspace_stop(
    resume: bool,
    runtime_loss: bool,
    evidence: bool,
    pinned: bool,
) -> bool {
    resume && runtime_loss && !evidence && pinned
}

// Rule — A lost settlement reply is confirmed only by the exact receipt and failed aggregate.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures interruption_readback_rule(receipt, aggregate, confirmed)))]
pub fn interruption_readback(receipt: bool, aggregate: bool) -> bool {
    receipt && aggregate
}
