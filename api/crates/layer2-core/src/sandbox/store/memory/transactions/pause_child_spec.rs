vstd::prelude::verus! {

pub open spec fn pause_roster_entry_rule(
    parent: &str, row_parent: &str, key: &str, id: &str, result: PauseRosterEntry,
) -> bool {
    match result {
        PauseRosterEntry::Include => row_parent@ == parent@ && key@ == id@,
        PauseRosterEntry::KeyMismatch => row_parent@ == parent@ && key@ != id@,
        PauseRosterEntry::OutsideParent => row_parent@ != parent@,
    }
}

pub open spec fn parkable(status: AgentStatus) -> bool {
    status is Ready || status is Working || status is WaitingApproval
}

pub open spec fn held_in_place(status: AgentStatus) -> bool {
    status is Starting || status is Paused
}

pub open spec fn pause_child_result(
    status: AgentStatus,
    agent_owner: &str,
    sandbox_owner: &str,
    turn: Option<u64>,
    timeout_present: bool,
    result: PauseChild,
) -> bool {
    let same_owner = agent_owner@ == sandbox_owner@;
    let settled = turn is None && !timeout_present;
    (result is Park <==> parkable(status) && same_owner)
        && (result is ForeignOwner <==> (parkable(status) || held_in_place(status)) && !same_owner)
        && (result is ActiveTurn <==> held_in_place(status) && same_owner && !settled)
        && (result is Preserve <==> (!(parkable(status) || held_in_place(status))
            || held_in_place(status) && same_owner && settled))
}

pub open spec fn pause_child_step_result<R>(
    record: &PauseChildRecord<R>, owner: &str, step: PauseChildStep<R>,
) -> bool {
    step.row == record.row && pause_child_result(
        record.status, record.owner, owner, record.turn, record.timeout_present, step.action,
    )
}

pub open spec fn pause_child_plan_result<R>(
    records: Seq<PauseChildRecord<R>>, owner: &str, steps: Seq<PauseChildStep<R>>,
) -> bool {
    steps.len() == records.len() && forall |i: int| 0 <= i < records.len()
        ==> pause_child_step_result(&records[i], owner, #[trigger] steps[i])
}

} // verus!
