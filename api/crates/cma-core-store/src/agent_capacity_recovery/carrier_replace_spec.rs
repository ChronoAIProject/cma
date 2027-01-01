verus! {

pub open spec fn recovery_carrier_replacement_rule(previous: CarrierPosition, next: CarrierPosition, allowed: bool) -> bool {
    allowed == (next.work_revision as int == previous.work_revision as int + 1
        && next.agent_revision > previous.agent_revision
        && next.through_sequence >= previous.through_sequence)
}

}
