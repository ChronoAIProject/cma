//! Exact terminal work eligibility for a claimed removal child.

use cma_sandbox_domain::lease::ActiveOpLease;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_child_work_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum RemovalSkillStatus {
    Pending,
    Installed,
    Failed,
}

/// Rule — A removed child requires settled operation, cleanup, and skill work.
#[cfg_attr(verus_keep_ghost, verus_spec(settled => ensures claimed_removal_child_work_settled_result(operation, cleanup_debt, cleanup_not_before, last_skill, settled)))]
pub fn claimed_removal_child_work_settled(
    operation: Option<&ActiveOpLease>,
    cleanup_debt: usize,
    cleanup_not_before: Option<&str>,
    last_skill: Option<RemovalSkillStatus>,
) -> bool {
    operation.is_none()
        && cleanup_debt == 0
        && cleanup_not_before.is_none()
        && !matches!(last_skill, Some(RemovalSkillStatus::Pending))
}
