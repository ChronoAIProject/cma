//! Which provider a Sandbox generation is bound to, and how that choice is stored.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_access_requests::owner_authority::begins_with;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Backend {
    AgentSandbox,
    Opensandbox,
}

/// Rule — The allocation choice selects Agent Sandbox, and every other choice selects OpenSandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(backend => ensures allocation_backend_rule(agent_sandbox, backend)))]
pub fn allocation_backend(agent_sandbox: bool) -> Backend {
    if agent_sandbox {
        Backend::AgentSandbox
    } else {
        Backend::Opensandbox
    }
}

/// Rule — Each provider is stored under its one recorded label.
#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures backend_label_rule(backend, label)))]
pub fn backend_label(backend: Backend) -> &'static str {
    match backend {
        Backend::AgentSandbox => "agent-sandbox",
        Backend::Opensandbox => "opensandbox",
    }
}

/// Rule — Only the two recorded labels name a provider. A missing or different label names none.
#[cfg_attr(verus_keep_ghost, verus_spec(backend => ensures recorded_backend_rule(label, backend)))]
pub fn recorded_backend(label: Option<&str>) -> Option<Backend> {
    let label = label?;
    if label == "agent-sandbox" {
        Some(Backend::AgentSandbox)
    } else if label == "opensandbox" {
        Some(Backend::Opensandbox)
    } else {
        None
    }
}

/// Rule — A generation is stored only when it fits the signed stored width, and then unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures stored_generation_rule(generation, stored)))]
pub fn stored_generation(generation: u64) -> Option<i64> {
    if generation <= i64::MAX as u64 {
        Some(generation as i64)
    } else {
        None
    }
}

/// The first bytes of every runtime ID that Agent Sandbox hands out.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_SANDBOX_ID: [u8; 14] = [
    b'a', b'g', b'e', b'n', b't', b'-', b's', b'a', b'n', b'd', b'b', b'o', b'x', b':',
];

/// Rule — Only an ID with the exact first bytes `agent-sandbox:` belongs to Agent Sandbox. Every other ID belongs to OpenSandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(backend => ensures runtime_backend_rule(runtime_id, backend)))]
pub fn runtime_backend(runtime_id: &str) -> Backend {
    allocation_backend(begins_with(runtime_id.as_bytes(), &AGENT_SANDBOX_ID))
}

/// Rule — A provider stands for the one allocation choice that selects it.
#[cfg_attr(verus_keep_ghost, verus_spec(agent_sandbox => ensures allocation_choice_rule(backend, agent_sandbox)))]
pub fn allocation_choice(backend: Backend) -> bool {
    match backend {
        Backend::AgentSandbox => true,
        Backend::Opensandbox => false,
    }
}
