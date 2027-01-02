use cma_operation_runner::fenced_timeout::workspace_removal_terminal::*;
use cma_sandbox_domain::status::WorktreeStatus;
use vstd::prelude::*;

verus! {
    pub fn terminal_fold_keeps_both_tails_and_the_first_refusal() {
        let agents: &[u64] = &[1, 2];
        let worktrees: &[u64] = &[3, 4];
        let extra_agents: &[u64] = &[1, 2, 5];
        let extra_worktrees: &[u64] = &[3, 4, 5];
        let settled = |agent: &u64| -> (answer: bool) ensures answer <==> *agent <= 2 {
            *agent <= 2
        };
        let status = |tree: &u64| -> (answer: WorktreeStatus)
            ensures (*tree <= 4 && answer is Removed) || (*tree > 4 && answer is Ready)
        {
            if *tree <= 4 { WorktreeStatus::Removed } else { WorktreeStatus::Ready }
        };
        let unreachable_status = |_: &u64| -> (answer: WorktreeStatus) requires false {
            WorktreeStatus::Removed
        };

        let _ = settled(&agents[0]);
        let _ = settled(&agents[1]);
        let _ = status(&worktrees[0]);
        let _ = status(&worktrees[1]);

        proof {
            assert(settled_agent_prefix(agents, settled, 2));
            assert(removed_worktree_prefix(worktrees, status, 2));

            assert(extra_agents@[2] == 5);
            assert(!settled.ensures((&extra_agents@[2],), true));
            assert(!settled_agent_prefix(extra_agents, settled, 3));

            assert(extra_worktrees@[2] == 5);
            assert(!status.ensures((&extra_worktrees@[2],), WorktreeStatus::Removed));
            assert(!removed_worktree_prefix(extra_worktrees, status, 3));
        }

        let exact = workspace_terminal_victims(agents, worktrees, settled, status);
        let agent_tail = workspace_terminal_victims(extra_agents, worktrees, settled, unreachable_status);
        let worktree_tail = workspace_terminal_victims(agents, extra_worktrees, settled, status);
        assert(exact && !agent_tail && !worktree_tail); // checks workspace_terminal_result as workspace_terminal_result with workspace_removal_terminal_client::terminal_fold_keeps_both_tails_and_the_first_refusal in workspace_removal_terminal::terminal_fold_keeps_both_tails_and_the_first_refusal
    }

    proof fn the_same_victims_and_evidence_have_one_answer<'a, A, W, F, S>(
        agents: &'a [A], worktrees: &'a [W], settled: F, status: S, first: bool, second: bool,
    )
        where F: Fn(&'a A) -> bool, S: Fn(&'a W) -> WorktreeStatus,
        requires workspace_terminal_answers(agents, worktrees, settled, status),
            workspace_terminal_result(agents, worktrees, settled, status, first),
            workspace_terminal_result(agents, worktrees, settled, status, second),
        ensures first == second,
    {}
}

use cma_operation_runner::removal::{RemovalChildScope, RemovalVictims};
use cma_sandbox_domain::lease::{lease_origin_rule, ActiveOpLease};
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus};

verus! {
    pub fn claimed_roster_distinguishes_corruption_from_drift(
        workspace: RemovalChildScope<'_>, admitted: RemovalVictims<'_>,
        agents: &[ObservedRemovalAgent<'_>], worktrees: &[ObservedRemovalWorktree<'_>],
    )
        requires !removal_worktrees_sound(workspace, worktrees, worktrees.len() as int),
            !removal_roster_lengths(admitted, agents, worktrees),
    {
        let verdict = memory_removal_roster(workspace, admitted, agents, worktrees);
        assert(verdict is Corrupt); // checks memory_removal_roster_result as memory_removal_roster_result with workspace_removal_terminal_client::claimed_roster_distinguishes_corruption_from_drift in workspace_removal_terminal::claimed_roster_distinguishes_corruption_from_drift
    }

    pub fn claimed_roster_requires_both_ordered_lists_and_both_links(
        scope: RemovalChildScope<'_>, agent_id: &str, worktree_id: &str, other: &str,
    )
        requires other@ != agent_id@, other@ != worktree_id@,
    {
        let agent = ObservedRemovalAgent {
            id: agent_id,
            scope,
            status: AgentStatus::Deleted,
            worktree: Some(RemovalAgentLink { workspace: scope.workspace_id, agent: Some(agent_id) }),
        };
        let worktree = ObservedRemovalWorktree {
            id: worktree_id,
            scope,
            expects_agent: true,
            agent: Some(RemovalWorktreeLink { workspace: scope.workspace_id, worktree: worktree_id }),
        };
        let expected = RemovalVictims { agents: &[agent_id], worktrees: &[worktree_id] };
        let missing = RemovalVictims { agents: &[], worktrees: &[worktree_id] };
        let wrong_id = RemovalVictims { agents: &[other], worktrees: &[worktree_id] };
        let deleted_unlinked = ObservedRemovalAgent {
            id: agent_id, scope, status: AgentStatus::Deleted, worktree: None,
        };
        let live_unlinked = ObservedRemovalAgent {
            id: agent_id, scope, status: AgentStatus::Stopped, worktree: None,
        };
        let wrong_backlink = ObservedRemovalWorktree {
            id: worktree_id,
            scope,
            expects_agent: true,
            agent: Some(RemovalWorktreeLink { workspace: scope.workspace_id, worktree: other }),
        };
        let exact = memory_removal_roster(scope, expected, &[agent], &[worktree]);
        let drift = memory_removal_roster(scope, missing, &[agent], &[worktree]);
        let changed = memory_removal_roster(scope, wrong_id, &[agent], &[worktree]);
        let deleted = memory_removal_roster(scope, expected, &[deleted_unlinked], &[worktree]);
        let live = memory_removal_roster(scope, missing, &[live_unlinked], &[worktree]);
        let reverse = memory_removal_roster(scope, expected, &[agent], &[wrong_backlink]);
        assert(exact is Matched);
        assert(drift is Conflict && changed is Conflict);
        assert(deleted is Conflict && reverse is Conflict);
        assert(live is Corrupt);
    }

    pub fn roster_gate_requires_exact_terminal_evidence() {
        let waiting = memory_removal_evidence(MemoryRemovalRoster::Matched, None);
        let wrong = memory_removal_evidence(MemoryRemovalRoster::Conflict, Some(true));
        let corrupt = memory_removal_evidence(MemoryRemovalRoster::Corrupt, Some(true));
        let terminal = memory_removal_evidence(MemoryRemovalRoster::Matched, Some(true));
        let missing = memory_removal_evidence(MemoryRemovalRoster::Matched, Some(false));
        let wrong_before_read = memory_removal_evidence(MemoryRemovalRoster::Conflict, None);
        let corrupt_before_read = memory_removal_evidence(MemoryRemovalRoster::Corrupt, None);
        assert(wrong_before_read is Conflict && corrupt_before_read is Corrupt);
        assert(waiting is Read && wrong is Conflict && corrupt is Corrupt && terminal is Accepted && missing is Conflict); // checks memory_removal_evidence_result as memory_removal_evidence_result with workspace_removal_terminal_client::roster_gate_requires_exact_terminal_evidence in workspace_removal_terminal::roster_gate_requires_exact_terminal_evidence
    }

    pub fn terminal_evidence_follows_the_complete_validation() {
        let wrong = memory_removal_terminal_input(false);
        let exact = memory_removal_terminal_input(true);
        assert(wrong is Conflict && exact is Read); // checks memory_removal_terminal_input_result as memory_removal_terminal_input_result with workspace_removal_terminal_client::terminal_evidence_follows_the_complete_validation in workspace_removal_terminal::terminal_evidence_follows_the_complete_validation
    }

    pub fn validation_reads_only_the_deleted_agents() {
        let live = memory_removal_agent_evidence(AgentStatus::Stopped, None);
        let irrelevant = memory_removal_agent_evidence(AgentStatus::Stopped, Some(false));
        assert(irrelevant is Accepted);
        let deleted = memory_removal_agent_evidence(AgentStatus::Deleted, None);
        let refused = memory_removal_agent_evidence(AgentStatus::Deleted, Some(false));
        let accepted = memory_removal_agent_evidence(AgentStatus::Deleted, Some(true));
        assert(live is Accepted && deleted is Read && refused is Conflict && accepted is Accepted); // checks memory_removal_agent_evidence_result as memory_removal_agent_evidence_result with workspace_removal_terminal_client::validation_reads_only_the_deleted_agents in workspace_removal_terminal::validation_reads_only_the_deleted_agents
    }

    pub fn offline_roster_needs_the_last_worktree() {
        let removed = MemoryOfflineWorktree { status: WorktreeStatus::Removed, linked_agent: None };
        let live = MemoryOfflineWorktree { status: WorktreeStatus::Ready, linked_agent: Some(AgentStatus::Stopped) };
        let deleted = MemoryOfflineWorktree { status: WorktreeStatus::Ready, linked_agent: Some(AgentStatus::Deleted) };
        let orphan = MemoryOfflineWorktree { status: WorktreeStatus::Ready, linked_agent: None };
        let empty = memory_offline_children(&[]);
        let eligible = memory_offline_children(&[removed, live]);
        let unlinked = memory_offline_children(&[removed, orphan]);
        assert(empty && eligible && !unlinked);
        let result = memory_offline_children(&[removed, live, deleted]);
        assert(!result); // checks memory_offline_children_result as memory_offline_children_result with workspace_removal_terminal_client::offline_roster_needs_the_last_worktree in workspace_removal_terminal::offline_roster_needs_the_last_worktree
    }

    pub fn retained_removal_reads_and_rechecks_in_order() {
        use MemoryRetainedObservation as Seen;
        let paused = memory_retained_action(Seen::Parent { status: SandboxStatus::Paused, stopped: true });
        let retired = memory_retained_action(Seen::Parent { status: SandboxStatus::Retired, stopped: true });
        let pending = memory_retained_action(Seen::Parent { status: SandboxStatus::Paused, stopped: false });
        assert(pending is SkipOfflineChildren);
        let terminal = memory_retained_action(Seen::Initial { terminal: true });
        let initial = memory_retained_action(Seen::Initial { terminal: false });
        let deleted = memory_retained_action(Seen::Child(AgentStatus::Deleted));
        let live = memory_retained_action(Seen::Child(AgentStatus::Stopped));
        let refused = memory_retained_action(Seen::Rechecked(false));
        let publish = memory_retained_action(Seen::Rechecked(true));
        assert(paused is ReadOfflineChildren && retired is SkipOfflineChildren && terminal is Recheck && initial is ReadChildren && deleted is SkipChild && live is SettleChild && refused is Conflict && publish is Publish); // checks memory_retained_action_result as memory_retained_action_result with workspace_removal_terminal_client::retained_removal_reads_and_rechecks_in_order in workspace_removal_terminal::retained_removal_reads_and_rechecks_in_order
    }

    pub fn the_retained_removal_lease_requires_its_original_origin(
        lease: &ActiveOpLease, origin: u64, other: u64,
    )
        requires lease_origin_rule(lease, origin), !lease_origin_rule(lease, other),
    {
        let accepted = memory_removal_lease(true, lease, origin);
        let wrong = memory_removal_lease(true, lease, other);
        let invalid = memory_removal_lease(false, lease, origin);
        assert(accepted && !wrong && !invalid); // checks memory_removal_lease_result as memory_removal_lease_result with workspace_removal_terminal_client::the_retained_removal_lease_requires_its_original_origin in workspace_removal_terminal::the_retained_removal_lease_requires_its_original_origin
    }
}
