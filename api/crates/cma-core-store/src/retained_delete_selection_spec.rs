verus! {

pub open spec fn removed_agent_home_result(
    slot: &str,
    incarnation: &str,
    home: &str,
    expected_home: &str,
    slot_allowed: bool,
    survives: bool,
    result: bool,
) -> bool {
    result <==> !survives && slot_allowed && slot@ == incarnation@ && home@ == expected_home@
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
    previous: Option<(i64, bool, bool)>,
    result: Option<i64>,
) -> bool {
    result == match previous {
        None => if delete_fence > 0 { Some(delete_fence) } else { None },
        Some((fence, same_receiver, next_receiver)) =>
            if delete_fence <= 0 || fence < delete_fence {
                None
            } else if same_receiver {
                Some(fence)
            } else if next_receiver && fence < i64::MAX {
                Some((fence + 1) as i64)
            } else {
                None
            },
    }
}

}
