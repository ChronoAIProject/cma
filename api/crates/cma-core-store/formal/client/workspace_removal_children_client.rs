use cma_core_store::workspace_removal_children::rules::*;
use cma_core_store::workspaces::rules::{cell_matches, StoredCell};
use cma_operation_runner::removal::{removal_child_belongs, RemovalChildScope, RemovalVictims};
use vstd::prelude::*;

verus! {
    pub fn an_agent_and_worktree_pair_names_both_sides(id: &str, worktree: &str, tree: &str, named: &str) {
        let paired = victims_name_each_other(VictimAgent { id, worktree, status: "ready" }, VictimWorktree { id: tree, agent: Some(named), status: "ready" });
        let agent = VictimAgent { id: "agt_1", worktree: "wkt_1", status: "ready" };
        let exact = victims_name_each_other(agent, VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "ready" });
        let taken = victims_name_each_other(agent, VictimWorktree { id: "wkt_1", agent: Some("agt_2"), status: "ready" });
        let elsewhere = victims_name_each_other(agent, VictimWorktree { id: "wkt_2", agent: Some("agt_1"), status: "ready" });
        let empty = victims_name_each_other(agent, VictimWorktree { id: "wkt_1", agent: None, status: "ready" });
        assert((paired <==> worktree@ == tree@ && named@ == id@) && exact && !taken && !elsewhere && !empty); // checks victim_pair_rule as workspace-removal-pair with workspace_removal_children_client::an_agent_and_worktree_pair_names_both_sides in workspace_removal_children::victims_keep_exact_pairs_and_finality
    }

    pub fn a_live_agent_needs_its_own_worktree(agent: VictimAgent<'_>, worktree: Option<VictimWorktree<'_>>) {
        let any = victim_agent_admission(agent, worktree);
        let ready = VictimAgent { id: "agt_1", worktree: "wkt_1", status: "ready" };
        let live = victim_agent_admission(ready, Some(VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "ready" }));
        let taken = victim_agent_admission(ready, Some(VictimWorktree { id: "wkt_1", agent: Some("agt_2"), status: "ready" }));
        let missing = victim_agent_admission(ready, None);
        let deleted = victim_agent_admission(VictimAgent { id: "agt_1", worktree: "wkt_1", status: "deleted" }, None);
        assert((worktree is None && agent.status@ != "deleted"@ ==> any is InconsistentLineage) && live is Live && taken is InconsistentLineage && missing is InconsistentLineage && deleted is RequireSettledDelete); // checks victim_admission_rule as workspace-removal-agent with workspace_removal_children_client::a_live_agent_needs_its_own_worktree in workspace_removal_children::victims_keep_exact_pairs_and_finality
    }

    pub fn a_worktree_cannot_name_an_agent_outside_the_removal() {
        let agents: &[VictimAgent<'_>] = &[VictimAgent { id: "agt_1", worktree: "wkt_1", status: "ready" }];
        let own: &[VictimWorktree<'_>] = &[VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "ready" }, VictimWorktree { id: "wkt_2", agent: None, status: "removed" }];
        let foreign: &[VictimWorktree<'_>] = &[VictimWorktree { id: "wkt_2", agent: Some("agt_1"), status: "ready" }];
        let complete = victim_backlinks_complete(agents, own);
        let moved = victim_backlinks_complete(agents, foreign);
        let absent = victim_backlinks_complete(&[], own);
        assert(agents@[0].id@ == "agt_1"@ && own@[0].id@ == "wkt_1"@ && foreign@[0].id@ == "wkt_2"@);
        assert(complete && !moved && !absent); // checks victim_backlinks_rule as workspace-removal-backlinks with workspace_removal_children_client::a_worktree_cannot_name_an_agent_outside_the_removal in workspace_removal_children::victims_keep_exact_pairs_and_finality
    }

    pub fn one_remaining_victim_keeps_the_removal_open() {
        let deleted: &[VictimAgent<'_>] = &[VictimAgent { id: "agt_1", worktree: "wkt_1", status: "deleted" }];
        let deleting: &[VictimAgent<'_>] = &[VictimAgent { id: "agt_1", worktree: "wkt_1", status: "deleting" }];
        let removed: &[VictimWorktree<'_>] = &[VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "removed" }];
        let removing: &[VictimWorktree<'_>] = &[VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "removing" }];
        let terminal = victims_are_terminal(deleted, removed);
        let nothing = victims_are_terminal(&[], &[]);
        let agent_open = victims_are_terminal(deleting, removed);
        let worktree_open = victims_are_terminal(deleted, removing);
        assert(deleting@[0].status@ == "deleting"@ && removing@[0].status@ == "removing"@);
        assert(terminal && nothing && !agent_open && !worktree_open); // checks victims_terminal_rule as workspace-removal-terminal with workspace_removal_children_client::one_remaining_victim_keeps_the_removal_open in workspace_removal_children::victims_keep_exact_pairs_and_finality
    }

    pub fn an_unowned_worktree_waits_for_the_runtime() {
        let ready: &[VictimAgent<'_>] = &[VictimAgent { id: "agt_1", worktree: "wkt_1", status: "ready" }];
        let deleted: &[VictimAgent<'_>] = &[VictimAgent { id: "agt_1", worktree: "wkt_1", status: "deleted" }];
        let owned: &[VictimWorktree<'_>] = &[VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "ready" }];
        let removed: &[VictimWorktree<'_>] = &[VictimWorktree { id: "wkt_1", agent: None, status: "removed" }];
        let settles = victims_can_settle_offline(ready, owned);
        let gone = victims_can_settle_offline(&[], removed);
        let ended = victims_can_settle_offline(deleted, owned);
        let unowned = victims_can_settle_offline(&[], owned);
        assert(ready@[0].status@ == "ready"@ && deleted@[0].status@ == "deleted"@ && owned@[0].status@ == "ready"@);
        assert(settles && gone && !ended && !unowned); // checks victims_offline_rule as workspace-removal-offline with workspace_removal_children_client::an_unowned_worktree_waits_for_the_runtime in workspace_removal_children::victims_keep_exact_pairs_and_finality
    }

    pub fn a_changed_child_is_not_locked(row: Ghost<spec_fn(VictimField) -> StoredCell>, observed: Ghost<spec_fn(VictimField) -> int>, other: Ghost<int>)
        requires other@ != observed@(VictimField::Revision), other@ != observed@(VictimField::Workspace), other@ != observed@(VictimField::Status),
    {
        let fields = victim_lock_fields();
        let ghost exact = |field: VictimField| StoredCell::One(observed@(field));
        let ghost later = |field: VictimField| if field is Revision { StoredCell::One(other@) } else { exact(field) };
        let ghost moved = |field: VictimField| if field is Workspace { StoredCell::One(other@) } else { exact(field) };
        let ghost ended = |field: VictimField| if field is Status { StoredCell::One(other@) } else { exact(field) };
        assert(victim_selected(fields, exact, observed@) && !victim_selected(fields, later, observed@) && !victim_selected(fields, moved, observed@) && !victim_selected(fields, ended, observed@) && (victim_selected(fields, row@, observed@) ==> cell_matches(row@(VictimField::Id), observed@(VictimField::Id)) && cell_matches(row@(VictimField::Owner), observed@(VictimField::Owner)) && cell_matches(row@(VictimField::Sandbox), observed@(VictimField::Sandbox)))); // checks victim_lock_rule as workspace-removal-lock with workspace_removal_children_client::a_changed_child_is_not_locked in workspace_removal_children::removal_children_keep_the_original_refusals_and_order
    }

    pub fn a_deleted_agent_is_accepted_only_settled() {
        use VictimAgentAdmission::{InconsistentLineage, Live, RequireSettledDelete};
        let foreign = victim_verdict(false, RequireSettledDelete, || -> (r: bool) requires false { true });
        let broken = victim_verdict(true, InconsistentLineage, || -> (r: bool) requires false { true });
        let open = victim_verdict(true, RequireSettledDelete, || -> (r: bool) ensures !r { false });
        let settled = victim_verdict(true, RequireSettledDelete, || -> (r: bool) ensures r { true });
        let live = victim_verdict(true, Live, || -> (r: bool) requires false { false });
        assert(foreign is Foreign && broken is Foreign && open is Unsettled && settled is Accepted && live is Accepted); // checks victim_verdict_rule as workspace-removal-verdict with workspace_removal_children_client::a_deleted_agent_is_accepted_only_settled in joined_evidence::an_agent_of_a_removal_needs_its_scope_and_its_settled_delete
    }

    pub fn parser_keeps_scope_pair_and_original_delete_order() {
        let own = RemovalChildScope { workspace_id: "wks_1", sandbox_id: "sbx_1", owner: "owner" };
        let foreign = RemovalChildScope { workspace_id: "wks_1", sandbox_id: "sbx_1", owner: "other" };
        let deleted = VictimAgent { id: "agt_1", worktree: "wkt_1", status: "deleted" };
        let live = VictimAgent { id: "agt_1", worktree: "wkt_1", status: "ready" };
        let same = Some(VictimWorktree { id: "wkt_1", agent: Some("agt_1"), status: "removed" });
        let moved = Some(VictimWorktree { id: "wkt_2", agent: Some("agt_1"), status: "ready" });
        let inside = removal_child_belongs(own, own);
        let outside = removal_child_belongs(own, foreign);
        let foreign_deleted = parse_victim_agent(own, foreign, deleted, same, || -> (result: bool) requires false { true });
        let broken_live = parse_victim_agent(own, own, live, moved, || -> (result: bool) requires false { true });
        let settled = parse_victim_agent(own, own, deleted, same, || -> (result: bool) ensures result { true });
        let unsettled = parse_victim_agent(own, own, deleted, same, || -> (result: bool) ensures !result { false });
        assert(foreign_deleted is Foreign && broken_live is Foreign && settled is Accepted && unsettled is Unsettled); // checks victim_observation_result as victim_observation_result with workspace_removal_children_client::parser_keeps_scope_pair_and_original_delete_order in workspace_removal_children::removal_children_keep_the_original_refusals_and_order
    }

    proof fn an_original_victim_observation_has_one_answer<F: FnOnce() -> bool>(
        workspace: RemovalChildScope<'_>, scope: RemovalChildScope<'_>, agent: VictimAgent<'_>,
        worktree: Option<VictimWorktree<'_>>, settled: F, first: VictimVerdict, second: VictimVerdict,
    )
        requires victim_observation_answers(workspace, scope, agent, worktree, settled),
            victim_observation_result(workspace, scope, agent, worktree, settled, first),
            victim_observation_result(workspace, scope, agent, worktree, settled, second),
        ensures first == second,
    {}

    /// The same Agent with the same settled Delete has one verdict.
    proof fn a_victim_has_one_verdict<F: FnOnce() -> bool>(
        belongs: bool, admission: VictimAgentAdmission, settled: F, one: VictimVerdict, other: VictimVerdict,
    )
        requires
            victim_settlement_answers(belongs, admission, settled),
            victim_verdict_rule(belongs, admission, settled, one),
            victim_verdict_rule(belongs, admission, settled, other),
        ensures
            one == other,
    {
    }
}

verus! {
    pub fn paused_controls_skip_only_a_terminal_roster_without_agents() {
        let removed = VictimWorktree { id: "tree", agent: None, status: "removed" };
        let live = VictimWorktree { status: "ready", ..removed };
        let deleted = VictimAgent { id: "agent", worktree: "tree", status: "deleted" };
        let skip = paused_removal_reuses_victims(&[], &[removed]);
        let controls = paused_removal_reuses_victims(&[], &[live]);
        let reread = paused_removal_reuses_victims(&[deleted], &[removed]);
        assert(skip && !controls && !reread); // checks paused_removal_reuses_victims_result with workspace_removal_children_client::paused_controls_skip_only_a_terminal_roster_without_agents in workspace_removal_children::paused_removal_reuses_only_an_agentless_terminal_snapshot
    }

    pub fn paused_reread_needs_the_same_complete_terminal_roster() {
        proof {
            reveal_strlit("agent");
            reveal_strlit("tree");
            reveal_strlit("other-agent");
            reveal_strlit("other-tree");
            assert("agent"@.len() == 5 && "other-agent"@.len() == 11);
            assert("tree"@.len() == 4 && "other-tree"@.len() == 10);
        }
        let deleted = VictimAgent { id: "agent", worktree: "tree", status: "deleted" };
        let removed = VictimWorktree { id: "tree", agent: Some("agent"), status: "removed" };
        let admitted = RemovalVictims { agents: &["agent"], worktrees: &["tree"] };
        let settle = paused_removal_reread(RemovalVictims { ..admitted }, &[deleted], &[removed]);
        let agent_drift = paused_removal_reread(RemovalVictims { ..admitted },
            &[VictimAgent { id: "other-agent", ..deleted }], &[removed]);
        let worktree_drift = paused_removal_reread(RemovalVictims { ..admitted }, &[deleted],
            &[VictimWorktree { id: "other-tree", ..removed }]);
        let live_agent = paused_removal_reread(RemovalVictims { ..admitted },
            &[VictimAgent { status: "deleting", ..deleted }], &[removed]);
        let live_tree = paused_removal_reread(admitted, &[deleted],
            &[VictimWorktree { status: "removing", ..removed }]);
        let ghost exact = settle && !agent_drift && !worktree_drift && !live_agent && !live_tree;
        assert(exact); // checks paused_removal_reread_result with workspace_removal_children_client::paused_reread_needs_the_same_complete_terminal_roster in workspace_removal_children::paused_removal_reread_requires_exact_ids_and_terminal_rows
    }
}
