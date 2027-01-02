//! Runtime process authority for prepared Workspace inspection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_process_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum WorkspaceProcessError<E> {
    Invalid,
    Model(E),
}

// Rule — Validate the durable Sandbox first, retaining its exact model error. Delivered credentials with an uncredentialed running process refuse, then require the actual stored Runtime binding before inspecting its Home.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_process_open_result(model, delivered, credential_ready, agent_processes, binding, result)))]
pub fn workspace_process_open<B, E>(
    model: Result<(), E>,
    delivered: bool,
    credential_ready: bool,
    agent_processes: u16,
    binding: Option<B>,
) -> Result<B, WorkspaceProcessError<E>> {
    if let Err(error) = model {
        return Err(WorkspaceProcessError::Model(error));
    }
    if delivered && !credential_ready && agent_processes != 0 {
        return Err(WorkspaceProcessError::Invalid);
    }
    binding.ok_or(WorkspaceProcessError::Invalid)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceProcessHome<'a, H> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: H,
}

// Rule — A retained process must supply the actual attached Home and a recorded generation. Only then request its identity using the exact Sandbox and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_process_home_result(sandbox, generation, attached, result)))]
pub fn workspace_process_home<'a, H>(
    sandbox: &'a str,
    generation: Option<u64>,
    attached: Option<H>,
) -> Option<WorkspaceProcessHome<'a, H>> {
    let home = attached?;
    let generation = generation?;
    Some(WorkspaceProcessHome {
        sandbox,
        generation,
        home,
    })
}

// Rule — Validate a process against the exact selected Sandbox, generation, and attached Home identity. If computing that identity fails, refuse the process before its observation can be accepted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_process_request_result(selected, result)))]
pub fn workspace_process_request<I, E>(
    selected: WorkspaceProcessHome<'_, Result<I, E>>,
) -> Option<WorkspaceProcessHome<'_, I>> {
    let home = selected.home.ok()?;
    Some(WorkspaceProcessHome {
        sandbox: selected.sandbox,
        generation: selected.generation,
        home,
    })
}

// Rule — Only an observation validated for the selected request is interpretable. A historical missing boot admits the validated process, an exact recorded boot matches, and a distinct recorded boot identifies replacement.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_process_match_result(validation, stored, observed, result)))]
pub fn workspace_process_match<E>(
    validation: Result<(), E>,
    stored: Option<&str>,
    observed: &str,
) -> Option<bool> {
    if validation.is_err() {
        return None;
    }
    Some(match stored {
        Some(stored) => stored == observed,
        None => true,
    })
}
