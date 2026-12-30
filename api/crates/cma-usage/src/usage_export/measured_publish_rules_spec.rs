use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn measured_head_matches_rule(
    actual: Option<MeasuredHead<'_>>, expected: Option<MeasuredHead<'_>>,
    same_resource: bool, accepted: bool,
) -> bool {
    accepted <==> match (actual, expected) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            &&& a.fact.spec_bytes() == b.fact.spec_bytes()
            &&& a.revision == b.revision
            &&& a.event.spec_bytes() == b.event.spec_bytes()
            &&& a.digest.spec_bytes() == b.digest.spec_bytes()
            &&& a.evidence.spec_bytes() == b.evidence.spec_bytes()
            &&& a.input.spec_bytes() == b.input.spec_bytes()
            &&& same_resource
        },
        _ => false,
    }
}

pub open spec fn measured_input_unchanged_rule(
    previous: Option<&str>, proposed: Option<&str>, unchanged: bool,
) -> bool {
    unchanged <==> (previous matches Some(before) && proposed matches Some(after)
        && before.spec_bytes() == after.spec_bytes())
}

pub open spec fn measured_publish_action_rule(
    predecessor_matches: bool, unchanged: bool, held: bool, advance: bool,
    result: Option<PublicationAction>,
) -> bool {
    &&& (result.is_none() <==> !predecessor_matches)
    &&& (result matches Some(action) ==> {
        &&& ((action.write is Hold) <==> held)
        &&& ((action.write is Fact) <==> !held && !unchanged)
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
