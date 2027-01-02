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
        && match workspace {
            Some((id, sandbox, owner)) => id@ == agent.workspace@ && sandbox@ == parent.0@ && owner@ == parent.1@,
            None => false,
        }
        && match worktree {
            Some((id, workspace, sandbox, owner)) =>
                id@ == agent.worktree@ && workspace@ == agent.workspace@ && sandbox@ == parent.0@ && owner@ == parent.1@,
            None => false,
        };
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
    result == if delete_fence <= 0 {
        None
    } else {
        match previous {
            None => Some((delete_fence, true)),
            Some((fence, prior)) => if fence < delete_fence || prior.sandbox@ != receiver.sandbox@
                || prior.home@ != receiver.home@ {
                None
            } else if prior.boot@ == receiver.boot@ && prior.generation == receiver.generation {
                Some((fence, false))
            } else if prior.boot@ != receiver.boot@ && prior.generation <= receiver.generation && fence < i64::MAX {
                Some(((fence + 1) as i64, true))
            } else {
                None
            },
        }
    }
}

}
