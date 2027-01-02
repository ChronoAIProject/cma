//! Check the retained rollback parent before locking its original owner slot.

use cma_sandbox_domain::status::SandboxStatus;
use layer2_core::sandbox::{
    observe_prepared_home, same_prepared_home_views, PreparedHome, RuntimeBinding, Sandbox,
};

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
pub struct CreateRollbackParent<'a> {
    pub owner: &'a str,
    pub origin: Option<(&'static str, &'a str)>,
    pub revision: u64,
    pub runtime: Option<&'a RuntimeBinding>,
    pub home: Option<PreparedHome<'a>>,
}

// formal: blocked — Borrow both actual parent records and observe their original Homes. | Provider collection traversal | terminal_parent_matches compares both exact input records. | create_rollback_parent::rollback_parent_keeps_owner_origin_revision_runtime_and_home
pub fn rollback_parent_matches(original: &Sandbox, current: &Sandbox) -> bool {
    terminal_parent_matches(&observe_parent(original), &observe_parent(current))
}

// formal: no decision — Borrow the owner, persisted origin identity, revision, runtime and Home of the same parent.
fn observe_parent(parent: &Sandbox) -> CreateRollbackParent<'_> {
    CreateRollbackParent {
        owner: parent.owner.as_str(),
        origin: parent.origin.replay_key(),
        revision: parent.revision,
        runtime: parent.runtime.as_ref(),
        home: observe_prepared_home(parent.lifecycle.home.as_deref()),
    }
}

/// Compare the exact rollback witnesses independently of the held lease.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures terminal_parent_matches_result(original, current, equal),
))]
pub fn terminal_parent_matches(
    original: &CreateRollbackParent<'_>,
    current: &CreateRollbackParent<'_>,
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
            (Some(left), Some(right)) => {
                cma_sandbox_domain::runtime_binding::same_runtime_binding(left, right)
            }
            _ => false,
        }
        && same_prepared_home_views(original.home.as_ref(), current.home.as_ref())
}
