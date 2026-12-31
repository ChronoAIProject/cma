verus! {

pub open spec fn task_in_sandbox_rule(own: TaskProgress, sandbox: SandboxState, shown: TaskProgress) -> bool {
    let kept = own is Failed || own is Stopped || sandbox is Active;
    match shown {
        TaskProgress::Paused => (kept && own is Paused) || (!kept && (sandbox is Pausing || sandbox is Paused)),
        TaskProgress::Failed => own is Failed || (!kept && sandbox is Failed),
        TaskProgress::Stopped => own is Stopped || (!kept && (sandbox is Retiring || sandbox is Retired)),
        TaskProgress::Starting => (kept && own is Starting)
            || (!kept && (sandbox is Provisioning || sandbox is Reviving || sandbox is Rotating)),
        _ => kept && shown == own,
    }
}

pub open spec fn agent_task_rule(status: AgentState, progress: Option<TaskProgress>) -> bool {
    let stopped = status is Stopping || status is Stopped || status is Deleting || status is Deleted;
    progress == if status is Ready {
        None::<TaskProgress>
    } else if stopped {
        Some(TaskProgress::Stopped)
    } else if status is Starting || status is Restarting {
        Some(TaskProgress::Starting)
    } else if status is Failed {
        Some(TaskProgress::Failed)
    } else if status is Paused {
        Some(TaskProgress::Paused)
    } else if status is Working {
        Some(TaskProgress::Working)
    } else {
        Some(TaskProgress::WaitingApproval)
    }
}

pub open spec fn open_task_work_rule(
    pending: bool, active: Option<u64>, queued: bool, unconfirmed: bool, first_open: bool, open: bool,
) -> bool {
    !open <==> active is None && !(pending || queued || unconfirmed || first_open)
}

pub open spec fn read_head_rule(same_agent: bool, sequence: u64, head: u64, counts: bool) -> bool {
    counts <==> sequence <= head && same_agent
}

pub open spec fn turn_gap_rule(same_agent: bool, turn: u64, gap: u64, completed: u64, damages: bool) -> bool {
    damages <==> turn < gap < completed && same_agent
}

pub open spec fn task_outcome_rule(
    event: TaskLogEvent, damaged: bool, purpose: CompletedTurn, progress: TaskProgress,
) -> bool {
    let whole = event is TurnCompleted && !damaged;
    match progress {
        TaskProgress::Completed => whole && (purpose is Task || purpose is Later),
        TaskProgress::NotStarted => event is Created || (whole && purpose is Setup),
        TaskProgress::Unknown => event is Other || (whole && purpose is Unnamed),
        TaskProgress::Failed => event is TurnFailed || (event is TurnCompleted && damaged),
        TaskProgress::Stopped => event is TurnInterrupted,
        TaskProgress::Working => event is TurnStarted,
        _ => false,
    }
}

}
