verus! {

pub open spec fn channel_binding_identity_rule(
    reference: &ChannelBindingReference, result: ChannelBindingIdentity,
) -> bool {
    &&& (result.binding@, result.bridge@, result.partition@, result.generation)
        == (reference.binding_id@, reference.bridge_id@, reference.partition_id@, reference.generation)
    &&& match (result.previous, &reference.previous_binding_id) {
        (Some(id), Some(retained)) => id@ == retained@,
        (None, None) => true,
        _ => false,
    }
}

pub open spec fn channel_predecessor_rule(
    next: ChannelBindingIdentity, predecessor: Option<ChannelBindingIdentity>, result: bool,
) -> bool {
    result == match (next.previous, predecessor) {
        (None, None) => true,
        (Some(id), Some(previous)) =>
            (id@, next.bridge@, next.partition@) == (previous.binding@, previous.bridge@, previous.partition@)
                && next.generation as int == previous.generation as int + 1,
        _ => false,
    }
}

pub open spec fn same_channel_binding(left: ChannelBindingIdentity, right: ChannelBindingIdentity) -> bool {
    let previous_equal = match (left.previous, right.previous) {
        (None, None) => true,
        (Some(left), Some(right)) => left@ == right@,
        _ => false,
    };
    previous_equal
        && (left.binding@, left.bridge@, left.partition@, left.generation)
            == (right.binding@, right.bridge@, right.partition@, right.generation)
}

pub open spec fn exact_channel_binding_rule(
    left: ChannelBindingIdentity, right: ChannelBindingIdentity, result: bool,
) -> bool {
    result == same_channel_binding(left, right)
}

pub open spec fn retained_channel_member_rule(
    active: Seq<ChannelBindingIdentity>, expected: ChannelBindingIdentity, result: bool,
) -> bool {
    result == (exists |i: int| 0 <= i < active.len() && #[trigger] same_channel_binding(active[i], expected))
}

pub open spec fn channel_actor_owns_introduced_rule(
    actor_bridge: &str, binding: ChannelBindingIdentity, result: bool,
) -> bool {
    result == (actor_bridge@ == binding.bridge@)
}

pub open spec fn channel_actor_owns_target_rule(
    actor_bridge: &str, binding: &str, action: ChannelExistingAction,
    active: Seq<ChannelBindingIdentity>, historical: Option<ChannelBindingIdentity>, result: bool,
) -> bool {
    let active_match = exists |i: int| 0 <= i < active.len() && (#[trigger] active[i]).binding@ == binding@;
    let first_matches = exists |i: int| {
        &&& 0 <= i < active.len()
        &&& (#[trigger] active[i]).binding@ == binding@
        &&& active[i].bridge@ == actor_bridge@
        &&& forall |prior: int| 0 <= prior < i ==> (#[trigger] active[prior]).binding@ != binding@
    };
    let historical_matches = action is Use && (historical matches Some(reference)
        && (reference.binding@, reference.bridge@) == (binding@, actor_bridge@));
    result == if active_match { first_matches } else { historical_matches }
}

pub open spec fn active_channel_position_rule(
    active: Seq<ChannelBindingIdentity>, binding: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(position) => position < active.len() && active[position as int].binding@ == binding@
            && forall |i: int| 0 <= i < position ==> (#[trigger] active[i]).binding@ != binding@,
        None => forall |i: int| 0 <= i < active.len() ==> (#[trigger] active[i]).binding@ != binding@,
    }
}

}
