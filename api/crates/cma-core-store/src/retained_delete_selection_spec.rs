verus! {

pub open spec fn removed_agent_home_result(
    component: Option<Option<&str>>,
    incarnation: &str,
    home: &str,
    expected_home: &str,
    slot_allowed: bool,
    retained: Seq<&str>,
    result: RemovedAgentMarker,
) -> bool {
    match component {
        None => result is OtherDirectory,
        Some(parsed) => match parsed {
            Some(slot) => {
                let exact = slot_allowed && slot@ == incarnation@ && home@ == expected_home@
                    && (forall|index: int| 0 <= index < retained.len() ==> (#[trigger] retained[index])@ != slot@);
                if exact { result is DeletedAgent } else { result is ConflictingAgent }
            },
            None => result is ConflictingAgent,
        },
    }
}

pub open spec fn removed_agent_evidence_result(
    agent: &RemovedAgentLineage<'_>,
    slot: &str,
    parent: (&str, &str),
    workspace: Option<(&str, &str, &str)>,
    worktree: Option<(&str, &str, &str, &str)>,
    qualified: bool,
    kind: Option<&str>,
    pause: Option<u64>,
    restore: u64,
    result: RemovedAgentMarker,
) -> bool {
    let same = qualified && agent.slot@ == slot@ && agent.sandbox@ == parent.0@ && agent.owner@ == parent.1@
        && (workspace matches Some((id, sandbox, owner))
            && id@ == agent.workspace@ && sandbox@ == parent.0@ && owner@ == parent.1@)
        && (worktree matches Some((id, workspace_id, sandbox, owner))
            && id@ == agent.worktree@ && workspace_id@ == agent.workspace@
            && sandbox@ == parent.0@ && owner@ == parent.1@);
    if !same {
        result is ConflictingAgent
    } else if kind.is_some() && kind.unwrap()@ == "offline"@ {
        if pause.is_some() && 0 < pause.unwrap() < restore {
            result is DeletedAgent
        } else {
            result is ConflictingAgent
        }
    } else {
        result is OtherDirectory
    }
}

pub open spec fn valid_markers(markers: Seq<RemovedAgentMarker>, end: int) -> bool {
    forall|index: int| 0 <= index < end ==>
        !(#[trigger] markers[index] is ConflictingAgent)
}

pub open spec fn exact_positions(markers: Seq<RemovedAgentMarker>, end: int, positions: Seq<usize>) -> bool {
    &&& forall|at: int| 0 <= at < positions.len() ==>
        (#[trigger] positions[at]) < end && markers[positions[at] as int] is DeletedAgent
    &&& forall|at: int, later: int| 0 <= at < later < positions.len() ==>
        (#[trigger] positions[at]) < (#[trigger] positions[later])
    &&& forall|index: int| 0 <= index < end && (#[trigger] markers[index] is DeletedAgent) ==>
        exists|at: int| 0 <= at < positions.len() && #[trigger] positions[at] == index
}

pub open spec fn selected_removed_agents(
    markers: Seq<RemovedAgentMarker>,
    result: Option<Vec<usize>>,
) -> bool {
    match result {
        Some(positions) => valid_markers(markers, markers.len() as int)
            && exact_positions(markers, markers.len() as int, positions@),
        None => !valid_markers(markers, markers.len() as int),
    }
}

pub open spec fn retained_delete_fence_result(
    delete_fence: i64,
    previous: Option<(i64, StopReceiver<'_>)>,
    receiver: &StopReceiver<'_>,
    result: Option<(i64, bool)>,
) -> bool {
    if delete_fence <= 0 {
        result is None
    } else {
        match previous {
            None => result matches Some((next, writes)) && next == delete_fence && writes,
            Some((fence, prior)) => if fence < delete_fence || prior.sandbox@ != receiver.sandbox@
                || prior.home@ != receiver.home@ {
                result is None
            } else if prior.boot@ == receiver.boot@ && prior.generation == receiver.generation {
                result matches Some((next, writes)) && next == fence && !writes
            } else if prior.boot@ != receiver.boot@ && prior.generation <= receiver.generation && fence < i64::MAX {
                result matches Some((next, writes)) && next == fence + 1 && writes
            } else {
                result is None
            },
        }
    }
}

pub open spec fn stop_marked_positions(markers: Seq<RemovedAgentMarker>) -> bool {
    exists|index: int| 0 <= index < markers.len() && (#[trigger] markers[index] is DeletedAgent)
}

pub open spec fn retained_stop_reservation_result<R>(
    candidate: Option<(R, Vec<RemovedAgentMarker>)>,
    result: RetainedStopReservation<R>,
) -> bool {
    match candidate {
        None => result is Conflict,
        Some((receiver, markers)) => {
            let end = markers@.len() as int;
            match result {
                RetainedStopReservation::Conflict => !valid_markers(markers@, end),
                RetainedStopReservation::NoStops =>
                    valid_markers(markers@, end) && !stop_marked_positions(markers@),
                RetainedStopReservation::Reserve(observed, positions) =>
                    valid_markers(markers@, end) && positions@.len() > 0
                        && observed == receiver && exact_positions(markers@, end, positions@),
            }
        },
    }
}

pub open spec fn retained_stop_dispatch_result(
    kind: MajorOpKind,
    phase: OpExecPhase,
    admitted_deadline: i64,
    result: Option<RetainedStopDispatch>,
) -> bool {
    let revive = kind is ReviveSandbox && phase is Executing;
    let image = kind is UpdateSandboxImage;
    match result {
        None => !(revive || image),
        Some(plan) => {
            &&& plan.comparison@ == "$lt"@
            &&& (revive && plan.payload is Revive && plan.status@ == "reviving"@
                    && plan.field@ == "op_revive_dispatch"@
                    && plan.deadline == RetainedStopDeadline::Admitted(admitted_deadline)
                || image && plan.payload is ImageUpdate && plan.status@ == "rotating"@
                    && (phase is Executing && plan.field@ == "op_image_update_target_dispatch"@
                            && plan.deadline == RetainedStopDeadline::Admitted(admitted_deadline)
                        || phase is FencingRollback && plan.field@ == "op_image_update_anchor_dispatch"@
                            && (plan.deadline matches RetainedStopDeadline::Stored(path)
                                && path@ == "$op_image_update_rollback.deadline_at_ms"@)))
        },
    }
}

pub open spec fn retained_stop_readback_result(exact: bool, result: Result<(), ()>) -> bool {
    (result is Ok) <==> exact
}

}
