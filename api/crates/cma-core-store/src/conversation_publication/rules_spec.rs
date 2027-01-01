verus! {

pub open spec fn turn_step_rule(settles: bool, answers: bool, done: TurnProgress, step: TurnStep) -> bool {
    let admitted = settles || done.admitted;
    let ready = admitted && done.paid;
    &&& (step is Admit <==> !admitted)
    &&& (step is Pay <==> admitted && !done.paid)
    &&& (step is Ask <==> ready && answers && done.accepted is None)
    &&& (step is End <==> ready && done.accepted == Some(false))
}

pub open spec fn context_boundary_rule(renews: bool, unsettled: Option<bool>, boundary: ContextBoundary) -> bool {
    &&& (boundary is ReadCommands <==> renews && unsettled is None)
    &&& (boundary is Conflict <==> renews && unsettled == Some(true))
}

pub open spec fn unsettled_commands_rule(query: UnsettledCommands) -> bool {
    &&& query.agent@ == "agent_id"@
    &&& query.status@ == "status"@
    &&& query.settled[0]@ == "completed"@
    &&& query.settled[1]@ == "failed"@
    &&& query.settled[2]@ == "cancelled"@
    &&& query.settled[3]@ == "interrupted"@
}

pub open spec fn legacy_plan_rule(installs: InstalledCheckpoint, plan: LegacyPlan) -> bool {
    &&& (plan.head_only <==> installs is Settlement)
    &&& (plan.carries <==> installs is Carried)
}

}
