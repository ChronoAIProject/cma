use cma_core_store::agent_admission_parents::rules::{parent_guard, AdmissionParent};
use vstd::prelude::*;

verus! {

fn each_parent_has_its_own_atomic_guard() {
    let workspace = parent_guard("workspace", 2, 3, AdmissionParent::Workspace(5));
    let sandbox = parent_guard("sandbox", 7, 11, AdmissionParent::Sandbox);
    assert(workspace.schema == 2 && workspace.revision == 3 && workspace.worktree == Some(5) && !workspace.retirement_absent && sandbox.schema == 7 && sandbox.revision == 11 && sandbox.worktree is None && sandbox.retirement_absent); // checks admission_parent_guard_rule with admission_parent_guard_client::each_parent_has_its_own_atomic_guard in agent_admission_parents::a_workspace_is_replaced_at_its_revision_and_number
}

}
