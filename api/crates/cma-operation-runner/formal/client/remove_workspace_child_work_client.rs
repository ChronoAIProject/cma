use cma_operation_runner::fenced_timeout::remove_workspace_child_work::*;
use cma_sandbox_domain::lease::ActiveOpLease;
use vstd::prelude::*;

verus! {

pub fn claimed_child_work_requires_all_settlement_observations(operation: &ActiveOpLease) {
    let empty = claimed_removal_child_work_settled(None, 0, None, None);
    let installed = claimed_removal_child_work_settled(None, 0, None, Some(RemovalSkillStatus::Installed));
    let failed = claimed_removal_child_work_settled(None, 0, None, Some(RemovalSkillStatus::Failed));
    let pending = claimed_removal_child_work_settled(None, 0, None, Some(RemovalSkillStatus::Pending));
    let held = claimed_removal_child_work_settled(Some(operation), 0, None, None);
    let debt = claimed_removal_child_work_settled(None, 1, None, None);
    let deferred = claimed_removal_child_work_settled(None, 0, Some(""), None);
    assert(empty && installed && failed && !pending && !held && !debt && !deferred); // checks claimed_removal_child_work_settled_result with remove_workspace_child_work_client::claimed_child_work_requires_all_settlement_observations in remove_workspace_child_work::claimed_child_work_requires_settled_operation_cleanup_and_skill
}

}
