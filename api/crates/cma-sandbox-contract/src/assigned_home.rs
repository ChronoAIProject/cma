use cma_runtime_wire::agent_sandbox::model::dns_label;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("assigned_home_spec.rs");

/// Rule — A claim is assigned once it names a Sandbox with a valid DNS label.
#[cfg_attr(verus_keep_ghost, verus_spec(assigned => ensures assigned_sandbox_rule(name, assigned)))]
pub fn assigned_sandbox_name(name: Option<&str>) -> Option<&str> {
    let name = name?;
    if dns_label(name) {
        Some(name)
    } else {
        None
    }
}
