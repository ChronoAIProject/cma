verus! {

pub open spec fn measured_publish_action_rule(
    predecessor_matches: bool, unchanged: bool, held: bool, advance: bool,
    result: Option<PublicationAction>,
) -> bool {
    &&& (result.is_none() <==> !predecessor_matches)
    &&& (result matches Some(action) ==> {
        &&& (action.write is Hold <==> held)
        &&& (action.write is Fact <==> !held && !unchanged)
        &&& (action.write is Unchanged <==> !held && unchanged)
        &&& (!action.retain_manifest <==> unchanged && !held && advance)
    })
}

pub open spec fn measured_position_update_rule(
    current: MeasuredPositions, replay: bool, minute_end: u64, floor: u64,
    result: MeasuredPositions,
) -> bool {
    if replay {
        &&& result.next == current.next
        &&& !result.replay_turn
        &&& (minute_end < current.next ==> result.replay == minute_end)
        &&& (minute_end >= current.next ==> result.replay <= floor && result.replay <= current.next
            && (result.replay == floor || result.replay == current.next))
    } else {
        &&& result.next == minute_end
        &&& result.replay == current.replay
        &&& (result.replay_turn <==> current.replay < minute_end)
    }
}

}
