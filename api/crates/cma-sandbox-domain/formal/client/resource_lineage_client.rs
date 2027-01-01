use cma_sandbox_domain::resource_access::lineage_rules::{
    assigned_agent_matches, lineage_ancestry_matches, lineage_target_matches, orphan_parents_match,
    stored_agent_matches, AgentIdentity, LineageRoot, WorkspaceIdentity, WorktreeIdentity,
};
use cma_types::resource_access::ResourceTarget;
use cma_types::WorktreeId;
use vstd::prelude::*;

verus! {

pub fn check_lineage_ancestry(
    root: LineageRoot<'_>, workspace: Option<WorkspaceIdentity<'_>>, worktree: WorktreeIdentity<'_>,
) {
    let accepted = lineage_ancestry_matches(root, workspace, Some(worktree));
    assert(accepted ==> workspace is Some && worktree.revision > 0); // checks lineage_ancestry_rule with resource_lineage_client::check_lineage_ancestry in resource_lineage::lineage_rules_preserve_exact_parents_and_target_depth
    proof {
        reveal_strlit("sandbox");
        reveal_strlit("owner");
        reveal_strlit("");
        assert("sandbox"@[0] == 's' && "owner"@[0] == 'o' && ""@.len() == 0);
    }
    let valid = lineage_ancestry_matches(LineageRoot { id: "sandbox", owner: "owner", revision: 1 }, None, None);
    let blank = lineage_ancestry_matches(LineageRoot { id: "sandbox", owner: "", revision: 1 }, None, None);
    assert(valid && !blank);
}

pub fn check_assigned_agent(
    sandbox: &str, owner: &str, workspace: WorkspaceIdentity<'_>,
    tree: WorktreeIdentity<'_>, agent: AgentIdentity<'_>,
) {
    let accepted = assigned_agent_matches(sandbox, owner, Some(workspace), Some(tree), agent);
    assert(accepted ==> agent.revision > 0 && tree.assigned_agent is Some && (tree.assigned_agent->0)@ == agent.id@); // checks assigned_agent_rule with resource_lineage_client::check_assigned_agent in resource_lineage::lineage_rules_preserve_exact_parents_and_target_depth
    let row = AgentIdentity { id: "agt", owner: "owner", sandbox_id: "sbx", workspace_id: "ws", worktree_id: "wt", revision: 1 };
    let space = WorkspaceIdentity { id: "ws", owner: "owner", sandbox_id: "sbx", revision: 1 };
    let branch = WorktreeIdentity { id: "wt", owner: "owner", sandbox_id: "sbx", workspace_id: "ws", assigned_agent: Some("agt"), revision: 1 };
    let valid = assigned_agent_matches("sbx", "owner", Some(space), Some(branch), row);
    let missing = assigned_agent_matches("sbx", "owner", None, Some(branch), row);
    assert(valid && !missing);
}

pub fn check_stored_agent(space: WorkspaceIdentity<'_>, branch: WorktreeIdentity<'_>, row: AgentIdentity<'_>, other: &str)
    requires
        branch.assigned_agent == Some(row.id), row.revision > 0, row.workspace_id@ == space.id@, row.worktree_id@ == branch.id@,
        other@ != row.owner@,
{
    let assigned = stored_agent_matches(row.sandbox_id, row.owner, Some(space), Some(branch), Some(row));
    let foreign = stored_agent_matches(row.sandbox_id, other, Some(space), Some(branch), Some(row));
    let detached = stored_agent_matches(row.sandbox_id, row.owner, Some(space), None, Some(row));
    let absent = stored_agent_matches(row.sandbox_id, other, None, None, None);
    let ghost exact = assigned && !foreign && !detached && absent;
    assert(exact); // checks stored_agent_rule with resource_lineage_client::check_stored_agent in resource_lineage_records::a_stored_agent_must_be_the_assigned_one
}

pub fn check_orphan_parents(agent: AgentIdentity<'_>, workspace: WorkspaceIdentity<'_>, worktree: WorktreeIdentity<'_>) {
    let accepted = orphan_parents_match(agent, workspace, worktree);
    assert(accepted ==> worktree.workspace_id@ == workspace.id@ && workspace.revision > 0); // checks orphan_parents_rule with resource_lineage_client::check_orphan_parents in resource_lineage::lineage_rules_preserve_exact_parents_and_target_depth
    let row = AgentIdentity { id: "agt", owner: "owner", sandbox_id: "sbx", workspace_id: "ws", worktree_id: "wt", revision: 1 };
    let space = WorkspaceIdentity { id: "ws", owner: "owner", sandbox_id: "sbx", revision: 1 };
    let branch = WorktreeIdentity { id: "wt", owner: "owner", sandbox_id: "sbx", workspace_id: "ws", assigned_agent: Some("agt"), revision: 1 };
    proof {
        reveal_strlit("owner");
        reveal_strlit("sbx");
        assert("owner"@[0] == 'o' && "sbx"@[0] == 's');
    }
    let valid = orphan_parents_match(row, space, branch);
    let wrong_space = WorkspaceIdentity { revision: 0, ..space };
    let invalid = orphan_parents_match(row, wrong_space, branch);
    assert(valid && !invalid);
}

pub fn check_lineage_target(
    target: &ResourceTarget, sandbox: &str, workspace: Option<&str>, worktree: Option<&str>, agent: Option<&str>,
) {
    let accepted = lineage_target_matches(target, sandbox, workspace, worktree, agent);
    assert(accepted && target is Worktree ==> agent is None); // checks lineage_target_rule with resource_lineage_client::check_lineage_target in resource_lineage::lineage_rules_preserve_exact_parents_and_target_depth
    let worktree_id = WorktreeId("wt".to_owned());
    let target = ResourceTarget::Worktree { worktree_id };
    let valid = lineage_target_matches(&target, "sbx", Some("ws"), Some("wt"), None);
    let expanded = lineage_target_matches(&target, "sbx", Some("ws"), Some("wt"), Some("agt"));
    assert(valid && !expanded);
}

}
