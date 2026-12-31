//! Decide when the first message of a Launch has a command, and under which policy it is admitted.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the stored binding of a Launch says about its command.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct BoundCommand {
    /// The command belongs to the owner of the Launch.
    pub of_owner: bool,
    pub has_response: bool,
}

/// Why a stored binding is damaged.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchRefusal {
    Owner,
    Response,
    Missing,
}

// Rule — An Agent from before the bindings has none in the database and none on its first message.
#[cfg_attr(verus_keep_ghost, verus_spec(unbound => ensures first_binding_absent_rule(stored, named, unbound)))]
pub fn is_unbound(stored: bool, named: bool) -> bool {
    !stored && !named
}

// Rule — A stored binding must give the owner of the Launch a command with a response. Only a Launch that names no binding may have none.
#[cfg_attr(verus_keep_ghost, verus_spec(outcome => ensures first_binding_launch_rule(bound, named, outcome)))]
pub fn launch_command(bound: Option<BoundCommand>, named: bool) -> Result<(), LaunchRefusal> {
    match bound {
        Some(command) => {
            if !command.of_owner {
                Err(LaunchRefusal::Owner)
            } else if !command.has_response {
                Err(LaunchRefusal::Response)
            } else {
                Ok(())
            }
        }
        None => {
            if named {
                Err(LaunchRefusal::Missing)
            } else {
                Ok(())
            }
        }
    }
}

// Rule — A Sandbox without a stored policy is at revision 0.
#[cfg_attr(verus_keep_ghost, verus_spec(revision => ensures first_binding_policy_rule(stored, revision)))]
pub fn policy_revision(stored: Option<u64>) -> u64 {
    match stored {
        Some(revision) => revision,
        None => 0,
    }
}
