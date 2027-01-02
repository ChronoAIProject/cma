verus! {

pub open spec fn recovery_carrier_replacement_rule(previous: CarrierPosition, next: CarrierPosition, allowed: bool) -> bool {
    allowed == (next.work_revision as int == previous.work_revision as int + 1
        && next.agent_revision > previous.agent_revision
        && next.through_sequence >= previous.through_sequence)
}

pub open spec fn recovery_carrier_successor_rule(same_request: bool, same_target: bool, previous: CarrierPosition, next: CarrierPosition, allowed: bool) -> bool {
    if same_request && same_target { recovery_carrier_replacement_rule(previous, next, allowed) }
    else { !allowed }
}

}
