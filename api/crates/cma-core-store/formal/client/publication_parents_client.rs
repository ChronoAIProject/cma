use cma_core_store::agent_worker_transaction::publication_parents::rules::*;
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn only_a_failed_startup_refuses_its_lineage() {
    proof { reveal_strlit("agent_lineage_invalid"); reveal_strlit("agent_open_failed"); reveal_strlit("owner"); reveal_strlit("sandbox"); }
    let invalid = Some(NamedFailure { class: "agent_lineage_invalid", detail: "owner" });
    let moved = Some(NamedFailure { class: "agent_lineage_invalid", detail: "sandbox" });
    let failed = Some(NamedFailure { class: "agent_open_failed", detail: "owner" });
    let step = RefusedStartup { current: AgentStatus::Starting, next: AgentStatus::Failed, starts: true, debts: 0, logged: invalid, kept: invalid };
    let refuses = refuses_lineage(&step);
    let other = refuses_lineage(&RefusedStartup { logged: failed, kept: failed, ..step });
    let silent = refuses_lineage(&RefusedStartup { logged: None, ..step });
    let forgotten = refuses_lineage(&RefusedStartup { kept: None, ..step });
    let changed = refuses_lineage(&RefusedStartup { kept: failed, ..step });
    let reworded = refuses_lineage(&RefusedStartup { kept: moved, ..step });
    let indebted = refuses_lineage(&RefusedStartup { debts: 1, ..step });
    let unnumbered = refuses_lineage(&RefusedStartup { starts: false, ..step });
    assert(refuses && !other && !silent && !forgotten && !changed && !reworded && !indebted && !unnumbered); // checks refused_startup_rule with publication_parents_client::only_a_failed_startup_refuses_its_lineage in publication_parents::only_a_failed_startup_refuses_its_lineage
}

fn a_rejected_lineage_is_published_as_its_refusal() {
    let own = workspace_owner(JudgedLineage::Authorized, false);
    let foreign = workspace_owner(JudgedLineage::Rejected { workspace_foreign: true }, true);
    let read = workspace_owner(JudgedLineage::Rejected { workspace_foreign: false }, true);
    let other = workspace_owner(JudgedLineage::Rejected { workspace_foreign: true }, false);
    assert(own == Some(WorkspaceOwner::Own) && foreign == Some(WorkspaceOwner::Foreign) && read == Some(WorkspaceOwner::Own) && other is None); // checks publication_owner_rule with publication_parents_client::a_rejected_lineage_is_published_as_its_refusal in publication_parents::a_rejected_lineage_is_published_as_its_refusal
}

fn only_a_waiting_startup_or_a_restart_is_rebuilt() {
    proof { reveal_strlit(""); reveal_strlit("m"); }
    let step = RebuiltStep { lineage: JudgedLineage::Authorized, base_commit: "", untouched: true, binds: true, waits: false,
        current: AgentStatus::Starting, next: AgentStatus::Starting, restarts: false };
    let binds = may_be_rebuilt(&step);
    let bound = may_be_rebuilt(&RebuiltStep { base_commit: "m", ..step });
    let rejected = may_be_rebuilt(&RebuiltStep { lineage: JudgedLineage::Rejected { workspace_foreign: false }, ..step });
    let restart = RebuiltStep { base_commit: "m", current: AgentStatus::Restarting, next: AgentStatus::Ready, restarts: true, ..step };
    let restarted = may_be_rebuilt(&restart);
    let failed = may_be_rebuilt(&RebuiltStep { next: AgentStatus::Failed, ..restart });
    assert(binds && !bound && !rejected && restarted && !failed); // checks rebuilt_publication_rule with publication_parents_client::only_a_waiting_startup_or_a_restart_is_rebuilt in publication_parents::only_a_waiting_startup_or_a_restart_is_rebuilt
}

fn a_newer_parent_asks_for_a_rebuild() {
    let newer = parent_is_newer(true, true);
    let gone = parent_is_newer(true, false);
    let fixed = parent_is_newer(false, true);
    assert(newer && !gone && !fixed); // checks newer_parent_rule with publication_parents_client::a_newer_parent_asks_for_a_rebuild in publication_parents::a_newer_parent_asks_for_a_rebuild
}

fn an_open_is_published_over_its_observation() {
    let same = open_parents_unchanged(true, true, true);
    let sandbox = open_parents_unchanged(false, true, true);
    let workspace = open_parents_unchanged(true, false, true);
    let worktree = open_parents_unchanged(true, true, false);
    assert(same && !sandbox && !workspace && !worktree); // checks observed_open_parents_rule with publication_parents_client::an_open_is_published_over_its_observation in publication_parents::an_open_is_published_over_its_observation
}

fn only_an_applied_write_settles_a_startup() {
    let applied = lease_settled(TransitionOutcome::Applied);
    let superseded = lease_settled(TransitionOutcome::Superseded);
    let stale = lease_settled(TransitionOutcome::StaleFence);
    assert(applied && !superseded && !stale); // checks settled_startup_lease_rule with publication_parents_client::only_an_applied_write_settles_a_startup in publication_parents::only_an_applied_write_settles_a_startup
}

}
