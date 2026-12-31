verus! {

pub open spec fn legacy_room_rule(through: u64, room: bool) -> bool {
    room <==> through + 1 <= 10_128
}

pub open spec fn admitted_assembly_rule(same_policy: Option<bool>, accepts: bool) -> bool {
    !accepts <==> same_policy == Some(false)
}

}
