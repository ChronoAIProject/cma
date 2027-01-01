//! Decide whether the evidence of a reviewed retirement lets its Sandbox end.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("eligibility_rules_spec.rs");

/// What the rows below the Sandbox say about the time before the cutoff.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RowFinding {
    pub agent_holds: bool,
    pub workspace_holds: bool,
}

/// What the live Agents, or a Sandbox without any, say about inactivity.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IdleFinding {
    pub live_agents_idle: bool,
    pub agentless: bool,
    pub agentless_idle: bool,
}

/// The evidence of one reviewed retirement. None means that it was not read yet.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementFacts<R> {
    pub member_valid: bool,
    pub cutoff: Option<u64>,
    pub control_queued: Option<bool>,
    pub commands_clear: Option<bool>,
    pub sessions_clear: Option<bool>,
    /// The answer of the log budget. It names a refusal, or nothing for a log within the budget.
    pub log_refusal: Option<Option<R>>,
    pub workspaces_settled: Option<bool>,
    pub rows: Option<RowFinding>,
    pub idle: Option<IdleFinding>,
}

/// The next step of a reviewed retirement.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementStep {
    ReadControl,
    ReadCommands,
    ReadSessions,
    ReadLogBudget,
    ReadWorkspaces,
    JudgeRows { cutoff: u64 },
    ReadActivities { cutoff: u64 },
    Fence,
    Refuse,
}

/// Read the evidence in one fixed order. The first refusal ends it, and only complete evidence fences the Agents.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures reviewed_retirement_step_rule(*facts, step)
))]
pub fn retirement_step<R>(facts: &RetirementFacts<R>) -> RetirementStep {
    if !facts.member_valid {
        return RetirementStep::Refuse;
    }
    match facts.control_queued {
        None => return RetirementStep::ReadControl,
        Some(true) => return RetirementStep::Refuse,
        Some(false) => {}
    }
    match facts.commands_clear {
        None => return RetirementStep::ReadCommands,
        Some(false) => return RetirementStep::Refuse,
        Some(true) => {}
    }
    match facts.sessions_clear {
        None => return RetirementStep::ReadSessions,
        Some(false) => return RetirementStep::Refuse,
        Some(true) => {}
    }
    match &facts.log_refusal {
        None => return RetirementStep::ReadLogBudget,
        Some(Some(_)) => return RetirementStep::Refuse,
        Some(None) => {}
    }
    match facts.workspaces_settled {
        None => return RetirementStep::ReadWorkspaces,
        Some(false) => return RetirementStep::Refuse,
        Some(true) => {}
    }
    let Some(cutoff) = facts.cutoff else {
        return RetirementStep::Refuse;
    };
    match &facts.rows {
        None => return RetirementStep::JudgeRows { cutoff },
        Some(rows) if rows.agent_holds || rows.workspace_holds => return RetirementStep::Refuse,
        Some(_) => {}
    }
    match &facts.idle {
        None => RetirementStep::ReadActivities { cutoff },
        Some(idle) if idle.live_agents_idle && (!idle.agentless || idle.agentless_idle) => {
            RetirementStep::Fence
        }
        Some(_) => RetirementStep::Refuse,
    }
}

/// One Agent row below the Sandbox. Its time is None when the stored text is no time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentRow<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    /// The owner and the ID of the Sandbox that is to be retired.
    pub parent_owner: &'a str,
    pub parent: &'a str,
    pub updated_at: Option<u64>,
    pub live: bool,
    pub work_settled: bool,
    pub work_leased: bool,
    pub turn_active: bool,
    pub messages_queued: bool,
    pub stop_requested: bool,
}

/// An Agent holds the retirement when it is foreign, recent, or ended with open work.
#[cfg_attr(verus_keep_ghost, verus_spec(holds =>
    ensures reviewed_agent_holds_rule(*row, cutoff, holds)
))]
pub fn agent_holds(row: &AgentRow<'_>, cutoff: u64) -> bool {
    let recent = match row.updated_at {
        Some(at) => at >= cutoff,
        None => true,
    };
    row.owner != row.parent_owner
        || row.sandbox != row.parent
        || recent
        || (!row.live
            && (!row.work_settled
                || row.work_leased
                || row.turn_active
                || row.messages_queued
                || row.stop_requested))
}

/// The Agents hold the retirement when any of them does, at whatever place it stands.
#[cfg_attr(verus_keep_ghost, verus_spec(holds =>
    ensures reviewed_agents_hold_rule(rows, cutoff, holds)
))]
pub fn any_agent_holds(rows: &[AgentRow<'_>], cutoff: u64) -> bool {
    let mut holds = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            holds == exists |i: int| 0 <= i < index && reviewed_agent_holds_rule(#[trigger] rows@[i], cutoff, true),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let held = agent_holds(&rows[index], cutoff);
        holds = holds || held;
        index += 1;
    }
    holds
}

/// One Workspace row below the Sandbox. An inner None is a stored text that is no time.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceRow {
    pub created_at: Option<u64>,
    pub ready_at: Option<Option<u64>>,
    pub removed_at: Option<Option<u64>>,
}

/// A Workspace holds the retirement when one of its recorded times is not before the cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(holds =>
    ensures reviewed_workspace_holds_rule(*row, cutoff, holds)
))]
pub fn workspace_holds(row: &WorkspaceRow, cutoff: u64) -> bool {
    let created_late = match row.created_at {
        Some(at) => at >= cutoff,
        None => true,
    };
    let ready_late = match row.ready_at {
        Some(Some(at)) => at >= cutoff,
        Some(None) => true,
        None => false,
    };
    let removed_late = match row.removed_at {
        Some(Some(at)) => at >= cutoff,
        Some(None) => true,
        None => false,
    };
    created_late || ready_late || removed_late
}

/// The Workspaces hold the retirement when any of them does, at whatever place it stands.
#[cfg_attr(verus_keep_ghost, verus_spec(holds =>
    ensures reviewed_workspaces_hold_rule(rows, cutoff, holds)
))]
pub fn any_workspace_holds(rows: &[WorkspaceRow], cutoff: u64) -> bool {
    let mut holds = false;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            holds == exists |i: int| 0 <= i < index && reviewed_workspace_holds_rule(#[trigger] rows@[i], cutoff, true),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let held = workspace_holds(&rows[index], cutoff);
        holds = holds || held;
        index += 1;
    }
    holds
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUTOFF: u64 = 100;

    fn clear() -> RetirementFacts<&'static str> {
        RetirementFacts {
            member_valid: true,
            cutoff: Some(CUTOFF),
            control_queued: Some(false),
            commands_clear: Some(true),
            sessions_clear: Some(true),
            log_refusal: Some(None),
            workspaces_settled: Some(true),
            rows: Some(RowFinding {
                agent_holds: false,
                workspace_holds: false,
            }),
            idle: Some(IdleFinding {
                live_agents_idle: true,
                agentless: false,
                agentless_idle: false,
            }),
        }
    }

    fn name(facts: &RetirementFacts<&'static str>) -> &'static str {
        match retirement_step(facts) {
            RetirementStep::ReadControl => "control",
            RetirementStep::ReadCommands => "commands",
            RetirementStep::ReadSessions => "sessions",
            RetirementStep::ReadLogBudget => "log",
            RetirementStep::ReadWorkspaces => "workspaces",
            RetirementStep::JudgeRows { cutoff: CUTOFF } => "rows",
            RetirementStep::ReadActivities { cutoff: CUTOFF } => "activities",
            RetirementStep::JudgeRows { .. } | RetirementStep::ReadActivities { .. } => "cutoff",
            RetirementStep::Fence => "fence",
            RetirementStep::Refuse => "refuse",
        }
    }

    type Change = fn(&mut RetirementFacts<&'static str>);

    #[test]
    fn a_reviewed_retirement_reads_in_order_and_ends_at_its_first_refusal() {
        assert_eq!(name(&clear()), "fence");
        let mut facts = clear();
        facts.member_valid = false;
        assert_eq!(name(&facts), "refuse");
        let reads: [(Change, Change, &str); 7] = [
            (
                |facts| facts.control_queued = None,
                |facts| facts.control_queued = Some(true),
                "control",
            ),
            (
                |facts| facts.commands_clear = None,
                |facts| facts.commands_clear = Some(false),
                "commands",
            ),
            (
                |facts| facts.sessions_clear = None,
                |facts| facts.sessions_clear = Some(false),
                "sessions",
            ),
            (
                |facts| facts.log_refusal = None,
                |facts| facts.log_refusal = Some(Some("over the budget")),
                "log",
            ),
            (
                |facts| facts.workspaces_settled = None,
                |facts| facts.workspaces_settled = Some(false),
                "workspaces",
            ),
            (
                |facts| facts.rows = None,
                |facts| facts.cutoff = None,
                "rows",
            ),
            (
                |facts| facts.idle = None,
                |facts| {
                    facts.idle = Some(IdleFinding {
                        live_agents_idle: false,
                        agentless: false,
                        agentless_idle: true,
                    });
                },
                "activities",
            ),
        ];
        for (position, (unread, refused, wanted)) in reads.iter().enumerate() {
            let mut facts = clear();
            for (later, _, _) in &reads[position..] {
                later(&mut facts);
            }
            assert_eq!(name(&facts), *wanted);
            refused(&mut facts);
            assert_eq!(name(&facts), "refuse", "{wanted}");
            let mut facts = clear();
            unread(&mut facts);
            assert_eq!(name(&facts), *wanted);
        }
    }

    #[test]
    fn a_held_row_or_a_sandbox_without_proved_inactivity_refuses() {
        for (agent_holds, workspace_holds) in [(true, false), (false, true), (true, true)] {
            let mut facts = clear();
            facts.rows = Some(RowFinding {
                agent_holds,
                workspace_holds,
            });
            assert_eq!(name(&facts), "refuse");
            facts.idle = None;
            assert_eq!(name(&facts), "refuse");
        }
        for (live_agents_idle, agentless, agentless_idle, wanted) in [
            (true, false, false, "fence"),
            (true, false, true, "fence"),
            (true, true, true, "fence"),
            (true, true, false, "refuse"),
            (false, false, true, "refuse"),
            (false, true, true, "refuse"),
        ] {
            let mut facts = clear();
            facts.idle = Some(IdleFinding {
                live_agents_idle,
                agentless,
                agentless_idle,
            });
            assert_eq!(name(&facts), wanted);
        }
    }

    fn quiet_agent(live: bool) -> AgentRow<'static> {
        AgentRow {
            owner: "owner",
            sandbox: "sandbox",
            parent_owner: "owner",
            parent: "sandbox",
            updated_at: Some(CUTOFF - 1),
            live,
            work_settled: true,
            work_leased: false,
            turn_active: false,
            messages_queued: false,
            stop_requested: false,
        }
    }

    #[test]
    fn an_agent_holds_for_each_of_its_facts_alone() {
        let always: [fn(&mut AgentRow<'static>); 5] = [
            |row| row.owner = "other",
            |row| row.sandbox = "other",
            |row| row.updated_at = None,
            |row| row.updated_at = Some(CUTOFF),
            |row| row.updated_at = Some(CUTOFF + 1),
        ];
        let ended: [fn(&mut AgentRow<'static>); 5] = [
            |row| row.work_settled = false,
            |row| row.work_leased = true,
            |row| row.turn_active = true,
            |row| row.messages_queued = true,
            |row| row.stop_requested = true,
        ];
        for live in [true, false] {
            assert!(!agent_holds(&quiet_agent(live), CUTOFF));
            for change in always {
                let mut row = quiet_agent(live);
                change(&mut row);
                assert!(agent_holds(&row, CUTOFF));
            }
            for change in ended {
                let mut row = quiet_agent(live);
                change(&mut row);
                assert_eq!(agent_holds(&row, CUTOFF), !live);
            }
        }
    }

    #[test]
    fn a_workspace_holds_for_each_recorded_time_alone() {
        let older = Some(CUTOFF - 1);
        let holds = |created_at, ready_at, removed_at| {
            let row = WorkspaceRow {
                created_at,
                ready_at,
                removed_at,
            };
            workspace_holds(&row, CUTOFF)
        };
        assert!(!holds(older, None, None));
        assert!(!holds(older, Some(older), Some(older)));
        for late in [None, Some(CUTOFF), Some(CUTOFF + 1)] {
            assert!(holds(late, None, None));
            assert!(holds(older, Some(late), None));
            assert!(holds(older, None, Some(late)));
        }
    }

    #[test]
    fn one_row_that_holds_is_enough_at_every_place() {
        let recent = || AgentRow {
            updated_at: Some(CUTOFF),
            ..quiet_agent(true)
        };
        let row = |at| WorkspaceRow {
            created_at: Some(at),
            ready_at: None,
            removed_at: None,
        };
        assert!(!any_agent_holds(&[], CUTOFF));
        assert!(!any_workspace_holds(&[], CUTOFF));
        assert!(any_agent_holds(&[recent()], CUTOFF));
        assert!(any_workspace_holds(&[row(CUTOFF)], CUTOFF));
        for place in 0..3 {
            let mut agents = [true, false, true].map(quiet_agent);
            let mut workspaces = [CUTOFF - 1, CUTOFF - 2, CUTOFF - 1].map(row);
            assert!(!any_agent_holds(&agents, CUTOFF));
            assert!(!any_workspace_holds(&workspaces, CUTOFF));
            agents[place] = recent();
            workspaces[place] = row(CUTOFF);
            assert!(any_agent_holds(&agents, CUTOFF), "{place}");
            assert!(any_workspace_holds(&workspaces, CUTOFF), "{place}");
        }
    }
}
