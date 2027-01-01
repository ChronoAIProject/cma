verus! {
pub open spec fn reviewed_control_passed<R>(facts: RetirementFacts<R>) -> bool {
    facts.member_valid && facts.control_queued == Some(false)
}

pub open spec fn reviewed_commands_passed<R>(facts: RetirementFacts<R>) -> bool {
    reviewed_control_passed(facts) && facts.commands_clear == Some(true)
}

pub open spec fn reviewed_sessions_passed<R>(facts: RetirementFacts<R>) -> bool {
    reviewed_commands_passed(facts) && facts.sessions_clear == Some(true)
}

pub open spec fn reviewed_log_passed<R>(facts: RetirementFacts<R>) -> bool {
    reviewed_sessions_passed(facts) && facts.log_refusal is Some && facts.log_refusal->Some_0 is None
}

pub open spec fn reviewed_workspaces_passed<R>(facts: RetirementFacts<R>) -> bool {
    reviewed_log_passed(facts) && facts.workspaces_settled == Some(true) && facts.cutoff is Some
}

pub open spec fn reviewed_rows_passed<R>(facts: RetirementFacts<R>) -> bool {
    reviewed_workspaces_passed(facts) && facts.rows is Some
        && !facts.rows->Some_0.agent_holds && !facts.rows->Some_0.workspace_holds
}

pub open spec fn reviewed_inactivity_passed<R>(facts: RetirementFacts<R>) -> bool {
    reviewed_rows_passed(facts) && facts.idle is Some && facts.idle->Some_0.live_agents_idle
        && (facts.idle->Some_0.agentless ==> facts.idle->Some_0.agentless_idle)
}

/// Each step has one exact condition. The conditions exclude each other, so the facts fix one step.
pub open spec fn reviewed_retirement_step_rule<R>(facts: RetirementFacts<R>, step: RetirementStep) -> bool {
    &&& (step is ReadControl <==> facts.member_valid && facts.control_queued is None)
    &&& (step is ReadCommands <==> reviewed_control_passed(facts) && facts.commands_clear is None)
    &&& (step is ReadSessions <==> reviewed_commands_passed(facts) && facts.sessions_clear is None)
    &&& (step is ReadLogBudget <==> reviewed_sessions_passed(facts) && facts.log_refusal is None)
    &&& (step is ReadWorkspaces <==> reviewed_log_passed(facts) && facts.workspaces_settled is None)
    &&& (step is JudgeRows <==> reviewed_workspaces_passed(facts) && facts.rows is None)
    &&& (step is ReadActivities <==> reviewed_rows_passed(facts) && facts.idle is None)
    &&& (step is Fence <==> reviewed_inactivity_passed(facts))
    &&& match step {
        RetirementStep::JudgeRows { cutoff } | RetirementStep::ReadActivities { cutoff } => facts.cutoff == Some(cutoff),
        _ => true,
    }
}

pub open spec fn reviewed_time_is_older(at: Option<u64>, cutoff: u64) -> bool {
    at is Some && at->Some_0 < cutoff
}

/// Only an own, older Agent lets the Sandbox end, and an ended one also without any open work.
pub open spec fn reviewed_agent_holds_rule(row: AgentRow<'_>, cutoff: u64, holds: bool) -> bool {
    let quiet = row.work_settled && !row.work_leased && !row.turn_active && !row.messages_queued && !row.stop_requested;
    !holds <==> row.owner@ == row.parent_owner@ && row.sandbox@ == row.parent@ && reviewed_time_is_older(row.updated_at, cutoff) && (row.live || quiet)
}

/// Only a Workspace whose recorded times are all older lets the Sandbox end.
pub open spec fn reviewed_workspace_holds_rule(row: WorkspaceRow, cutoff: u64, holds: bool) -> bool {
    !holds <==> reviewed_time_is_older(row.created_at, cutoff)
        && (row.ready_at is Some ==> reviewed_time_is_older(row.ready_at->Some_0, cutoff))
        && (row.removed_at is Some ==> reviewed_time_is_older(row.removed_at->Some_0, cutoff))
}

/// One Agent that holds is enough, wherever it stands in the list.
pub open spec fn reviewed_agents_hold_rule(rows: &[AgentRow<'_>], cutoff: u64, holds: bool) -> bool {
    holds <==> exists |i: int| 0 <= i < rows@.len() && reviewed_agent_holds_rule(#[trigger] rows@[i], cutoff, true)
}

/// One Workspace that holds is enough, wherever it stands in the list.
pub open spec fn reviewed_workspaces_hold_rule(rows: &[WorkspaceRow], cutoff: u64, holds: bool) -> bool {
    holds <==> exists |i: int| 0 <= i < rows@.len() && reviewed_workspace_holds_rule(#[trigger] rows@[i], cutoff, true)
}
}
