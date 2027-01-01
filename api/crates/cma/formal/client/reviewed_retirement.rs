//! Independent assertions for the evidence of a reviewed retirement.
use cma::store::sandbox_maintenance::reviewed_retirement::eligibility_rules::{
    agent_holds, any_agent_holds, any_workspace_holds, retirement_step, reviewed_agent_holds_rule,
    reviewed_workspace_holds_rule, workspace_holds, AgentRow, IdleFinding, RetirementFacts,
    RetirementStep, RowFinding, WorkspaceRow,
};
use vstd::prelude::*;

verus! {
pub fn check_reviewed_order<R>(refusal: R) {
    let mut facts: RetirementFacts<R> = RetirementFacts {
        member_valid: true, cutoff: Some(9), control_queued: None, commands_clear: None,
        sessions_clear: None, log_refusal: None, workspaces_settled: None, rows: None, idle: None,
    };
    let first = retirement_step(&facts);
    facts.control_queued = Some(false);
    let second = retirement_step(&facts);
    facts.commands_clear = Some(true);
    let third = retirement_step(&facts);
    facts.sessions_clear = Some(true);
    let fourth = retirement_step(&facts);
    facts.log_refusal = Some(None);
    let fifth = retirement_step(&facts);
    facts.workspaces_settled = Some(true);
    let sixth = retirement_step(&facts);
    facts.rows = Some(RowFinding { agent_holds: false, workspace_holds: false });
    let seventh = retirement_step(&facts);
    facts.idle = Some(IdleFinding { live_agents_idle: true, agentless: true, agentless_idle: true });
    let last = retirement_step(&facts);
    assert(first is ReadControl && second is ReadCommands && third is ReadSessions && fourth is ReadLogBudget);
    assert(fifth is ReadWorkspaces && sixth == (RetirementStep::JudgeRows { cutoff: 9 }) && seventh == (RetirementStep::ReadActivities { cutoff: 9 }));
    facts.log_refusal = Some(Some(refusal));
    let over_budget = retirement_step(&facts);
    assert(last is Fence && over_budget is Refuse); // checks reviewed_retirement_step_rule with check_reviewed_order in a_reviewed_retirement_reads_in_order_and_ends_at_its_first_refusal
}

pub fn check_reviewed_refusals<R>(facts: RetirementFacts<R>) {
    let step = retirement_step(&facts);
    assert(!facts.member_valid ==> step is Refuse);
    assert(facts.control_queued == Some(true) ==> step is Refuse);
    assert(step is Fence ==> facts.control_queued == Some(false) && facts.commands_clear == Some(true) && facts.sessions_clear == Some(true));
    assert(step is Fence ==> facts.log_refusal == Some(None::<R>) && facts.workspaces_settled == Some(true) && facts.cutoff is Some);
    assert(step is Fence ==> !facts.rows->Some_0.agent_holds && !facts.rows->Some_0.workspace_holds && facts.idle->Some_0.live_agents_idle);
    assert(facts.control_queued == Some(false) && facts.commands_clear == Some(false) ==> step is Refuse);
    assert(facts.control_queued == Some(false) && facts.commands_clear == Some(true) && facts.sessions_clear == Some(false) ==> step is Refuse);
    assert(facts.idle is Some && facts.idle->Some_0.agentless && !facts.idle->Some_0.agentless_idle ==> !(step is Fence));
}

pub fn check_reviewed_agent(row: AgentRow<'_>, cutoff: u64, owner: &str, parent: &str, other: &str)
    requires other@ != owner@, other@ != parent@,
{
    let holds = agent_holds(&row, cutoff);
    assert(!holds ==> row.owner@ == row.parent_owner@ && row.sandbox@ == row.parent@);
    assert(!holds ==> row.updated_at is Some && row.updated_at->Some_0 < cutoff);
    assert(!holds && !row.live ==> row.work_settled && !row.work_leased && !row.turn_active && !row.messages_queued && !row.stop_requested);
    let ended = AgentRow { owner, sandbox: parent, parent_owner: owner, parent, updated_at: Some(8), live: false, work_settled: true, work_leased: false, turn_active: false, messages_queued: false, stop_requested: false };
    let quiet = agent_holds(&ended, 9);
    let live = agent_holds(&AgentRow { live: true, work_settled: false, work_leased: true, turn_active: true, messages_queued: true, stop_requested: true, ..ended }, 9);
    let unowned = agent_holds(&AgentRow { owner: other, ..ended }, 9);
    let foreign = agent_holds(&AgentRow { sandbox: other, ..ended }, 9);
    let equal = agent_holds(&AgentRow { updated_at: Some(9), ..ended }, 9);
    let unknown = agent_holds(&AgentRow { updated_at: None, ..ended }, 9);
    let stopping = agent_holds(&AgentRow { stop_requested: true, ..ended }, 9);
    assert(!quiet && !live && unowned && foreign && equal && unknown && stopping); // checks reviewed_agent_holds_rule with check_reviewed_agent in an_agent_holds_for_each_of_its_facts_alone
}

pub fn check_reviewed_workspace(row: WorkspaceRow, cutoff: u64) {
    let holds = workspace_holds(&row, cutoff);
    assert(!holds ==> row.created_at is Some && row.created_at->Some_0 < cutoff);
    let bare = workspace_holds(&WorkspaceRow { created_at: Some(8), ready_at: None, removed_at: None }, 9);
    let older = workspace_holds(&WorkspaceRow { created_at: Some(7), ready_at: Some(Some(8)), removed_at: Some(Some(8)) }, 9);
    let unreadable = workspace_holds(&WorkspaceRow { created_at: Some(7), ready_at: Some(None), removed_at: None }, 9);
    let ready_late = workspace_holds(&WorkspaceRow { created_at: Some(7), ready_at: Some(Some(9)), removed_at: None }, 9);
    let removed_late = workspace_holds(&WorkspaceRow { created_at: Some(7), ready_at: None, removed_at: Some(Some(9)) }, 9);
    assert(!bare && !older && unreadable && ready_late && removed_late); // checks reviewed_workspace_holds_rule with check_reviewed_workspace in a_workspace_holds_for_each_recorded_time_alone
}

pub fn check_reviewed_agents(owner: &str, parent: &str) {
    let quiet = AgentRow { owner, sandbox: parent, parent_owner: owner, parent, updated_at: Some(8), live: true, work_settled: true, work_leased: false, turn_active: false, messages_queued: false, stop_requested: false };
    let recent = AgentRow { updated_at: Some(9), ..quiet };
    let none: &[AgentRow<'_>] = &[];
    let empty = any_agent_holds(none, 9);
    let one: &[AgentRow<'_>] = &[AgentRow { ..recent }];
    let others: &[AgentRow<'_>] = &[AgentRow { ..quiet }, AgentRow { ..quiet }];
    let first: &[AgentRow<'_>] = &[AgentRow { ..recent }, AgentRow { ..quiet }];
    let last: &[AgentRow<'_>] = &[AgentRow { ..quiet }, AgentRow { ..recent }];
    let (single, free) = (any_agent_holds(one, 9), any_agent_holds(others, 9));
    let (leading, closing) = (any_agent_holds(first, 9), any_agent_holds(last, 9));
    assert(reviewed_agent_holds_rule(one@[0], 9, true) && reviewed_agent_holds_rule(first@[0], 9, true) && reviewed_agent_holds_rule(last@[1], 9, true));
    assert(!empty && single && !free && leading && closing); // checks reviewed_agents_hold_rule with check_reviewed_agents in one_row_that_holds_is_enough_at_every_place
}

pub fn check_reviewed_workspaces() {
    let none: &[WorkspaceRow] = &[];
    let one: &[WorkspaceRow] = &[WorkspaceRow { created_at: Some(9), ready_at: None, removed_at: None }];
    let others: &[WorkspaceRow] = &[WorkspaceRow { created_at: Some(8), ready_at: None, removed_at: None }, WorkspaceRow { created_at: Some(7), ready_at: None, removed_at: None }];
    let first: &[WorkspaceRow] = &[WorkspaceRow { created_at: Some(9), ready_at: None, removed_at: None }, WorkspaceRow { created_at: Some(8), ready_at: None, removed_at: None }];
    let last: &[WorkspaceRow] = &[WorkspaceRow { created_at: Some(8), ready_at: None, removed_at: None }, WorkspaceRow { created_at: Some(9), ready_at: None, removed_at: None }];
    let (empty, single, free) = (any_workspace_holds(none, 9), any_workspace_holds(one, 9), any_workspace_holds(others, 9));
    let (leading, closing) = (any_workspace_holds(first, 9), any_workspace_holds(last, 9));
    assert(reviewed_workspace_holds_rule(one@[0], 9, true) && reviewed_workspace_holds_rule(first@[0], 9, true) && reviewed_workspace_holds_rule(last@[1], 9, true));
    assert(!empty && single && !free && leading && closing); // checks reviewed_workspaces_hold_rule with check_reviewed_workspaces in one_row_that_holds_is_enough_at_every_place
}
}
