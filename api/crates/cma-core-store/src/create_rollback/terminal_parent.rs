//! Check the retained rollback parent before locking its original owner slot.

use cma_sandbox_domain::runtime_binding::{same_runtime_binding, RuntimeBinding};
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("terminal_parent_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateRollbackSnapshot<R> {
    Parent(Option<R>),
    Status { row: R, status: SandboxStatus },
    OwnerLock { row: R, matched: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateRollbackParentStep<R> {
    Conflict,
    DecodeStatus(R),
    CheckProvisioningParent(R),
    DecodeTerminalCustody(R),
    Locked(R),
}

/// A provisioning parent locks the original owner. A terminal parent is
/// classified by its retained custody without writing that owner row.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures terminal_parent_step_result(observed, step),
))]
pub fn terminal_parent_step<R>(observed: CreateRollbackSnapshot<R>) -> CreateRollbackParentStep<R> {
    match observed {
        CreateRollbackSnapshot::Parent(Some(row)) => CreateRollbackParentStep::DecodeStatus(row),
        CreateRollbackSnapshot::Status {
            row,
            status: SandboxStatus::Provisioning,
        } => CreateRollbackParentStep::CheckProvisioningParent(row),
        CreateRollbackSnapshot::Status { row, .. } => {
            CreateRollbackParentStep::DecodeTerminalCustody(row)
        }
        CreateRollbackSnapshot::OwnerLock { row, matched: 1 } => {
            CreateRollbackParentStep::Locked(row)
        }
        _ => CreateRollbackParentStep::Conflict,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CreateRollbackParent<'a, H> {
    pub owner: &'a str,
    pub origin: Option<(&'static str, &'a str)>,
    pub revision: u64,
    pub runtime: Option<&'a RuntimeBinding>,
    pub home: Option<&'a H>,
}

/// Compare the exact rollback witnesses independently of the held lease.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    requires terminal_parent_home_one_answer(original, current, same_home),
    ensures terminal_parent_matches_result(original, current, same_home, equal),
))]
pub fn terminal_parent_matches<'a, H, F: FnOnce(&'a H, &'a H) -> bool>(
    original: &CreateRollbackParent<'a, H>,
    current: &CreateRollbackParent<'a, H>,
    same_home: F,
) -> bool {
    original.owner == current.owner
        && match (original.origin, current.origin) {
            (None, None) => true,
            (Some((left_tag, left_key)), Some((right_tag, right_key))) => {
                left_tag == right_tag && left_key == right_key
            }
            _ => false,
        }
        && original.revision == current.revision
        && match (original.runtime, current.runtime) {
            (None, None) => true,
            (Some(left), Some(right)) => same_runtime_binding(left, right),
            _ => false,
        }
        && match (original.home, current.home) {
            (None, None) => true,
            (Some(left), Some(right)) => same_home(left, right),
            _ => false,
        }
}
