use cma_sandbox_domain::status::AgentStatus;
use cma_sandbox_domain::store::{
    agent_belongs_to_owner, agent_occupies_worktree, check_fresh_agent, sandbox_agent_row,
    SandboxStoreError,
};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_agent_row(sandbox: &str, parent: &str, key: &str, identity: &str) {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let selected = sandbox_agent_row("a", "a", "b", "b");
    let outside = sandbox_agent_row("a", "b", "a", "b");
    let corrupt = sandbox_agent_row("a", "a", "a", "b");
    assert(selected == Ok(true) && outside == Ok(false) && corrupt is Err);
    assert(corrupt->Err_0@ == "stored Agent key disagrees with its identity"@); // checks sandbox_agent_row_rule with agent_store_client::check_sandbox_agent_row in store_cases::agent_store_checks_creation_evidence_before_worktree_and_pages_only_the_owner
    let result = sandbox_agent_row(sandbox, parent, key, identity);
    assert(result == Ok(false) <==> sandbox@ != parent@);
    assert(result == Ok(true) <==> sandbox@ == parent@ && key@ == identity@);
    assert(result is Err <==> sandbox@ == parent@ && key@ != identity@);
}

pub fn check_agent_creation(resolved: bool, installations: usize, recoveries: usize) {
    let initial = check_fresh_agent(false, 0, 0);
    let retained = check_fresh_agent(false, 0, 1);
    assert(initial == Ok(()) && retained == Err(SandboxStoreError::Conflict)); // checks fresh_agent_rule with agent_store_client::check_agent_creation in store_cases::agent_store_checks_creation_evidence_before_worktree_and_pages_only_the_owner
    let material = check_fresh_agent(true, 0, 0);
    let installed = check_fresh_agent(false, 1, 0);
    assert(material == Err(SandboxStoreError::Conflict) && installed == Err(SandboxStoreError::Conflict));
    let result = check_fresh_agent(resolved, installations, recoveries);
    assert(result == Err(SandboxStoreError::Conflict) <==> resolved || installations > 0 || recoveries > 0);
}

pub fn check_worktree_occupancy(stored: &str, requested: &str, status: AgentStatus) {
    let failed = agent_occupies_worktree("a", "a", AgentStatus::Failed);
    let deleted = agent_occupies_worktree("a", "a", AgentStatus::Deleted);
    assert(failed && !deleted); // checks agent_worktree_rule with agent_store_client::check_worktree_occupancy in store_cases::agent_store_checks_creation_evidence_before_worktree_and_pages_only_the_owner
    let unrelated = agent_occupies_worktree("a", "b", AgentStatus::Ready);
    assert(!unrelated);
    let result = agent_occupies_worktree(stored, requested, status);
    assert(!result <==> stored@ != requested@ || status is Deleted);
}

pub fn check_agent_owner(stored: &str, requested: &str) {
    let same = agent_belongs_to_owner("a", "a");
    let other = agent_belongs_to_owner("a", "b");
    assert(same && !other); // checks agent_owner_rule with agent_store_client::check_agent_owner in store_cases::agent_store_checks_creation_evidence_before_worktree_and_pages_only_the_owner
    let result = agent_belongs_to_owner(stored, requested);
    assert(result <==> requested@ == stored@);
}

}
