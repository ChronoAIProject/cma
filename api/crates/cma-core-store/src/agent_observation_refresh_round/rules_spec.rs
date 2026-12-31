verus! {

pub open spec fn refresh_round_time_rule(remaining_ms: u128, valid: bool) -> bool {
    valid == (remaining_ms >= 1)
}

pub open spec fn refresh_round_successor_rule(current: i64, result: Option<i64>) -> bool {
    match result {
        None => current == i64::MAX,
        Some(next) => next as int == current as int + 1,
    }
}

pub open spec fn refresh_member_filter_rule(member: &str, protocol: i64, plan: MemberFilter<'_>) -> bool {
    &&& plan.id_field@ == "_id"@
    &&& plan.member@ == member@
    &&& plan.draining_field@ == "draining"@
    &&& !plan.draining
    &&& plan.protocol_field@ == "protocol"@
    &&& plan.protocol == protocol
    &&& plan.expiry_field@ == "expires_at"@
    &&& plan.type_operator@ == "$type"@
    &&& plan.expiry_type@ == "date"@
    &&& plan.expression@ == "$expr"@
    &&& plan.comparison@ == "$gt"@
    &&& plan.expiry_reference@ == "$expires_at"@
    &&& plan.current_time@ == "$$NOW"@
}

}
