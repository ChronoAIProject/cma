use cma_runtime_wire::agent::PermissionLevel;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("hosted_runtime_policy_spec.rs");

// Rule — Project the original permission mode and ownership of the provider credential.
#[cfg_attr(verus_keep_ghost, verus_spec(settings => ensures
    codex_hosted_open_rule(permission, own_credential, settings)
))]
pub fn codex_hosted_open(
    permission: PermissionLevel,
    own_credential: bool,
) -> (&'static str, bool) {
    let mode = match permission {
        PermissionLevel::Guarded => "read-only",
        PermissionLevel::Autonomous => "agent-full-access",
    };
    (mode, own_credential)
}
