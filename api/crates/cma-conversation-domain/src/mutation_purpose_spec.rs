verus! {

pub open spec fn approval_mutation_rule(guarded: bool, resolves: bool, answers: bool) -> bool {
    !answers <==> !guarded || !resolves
}

pub open spec fn context_mutation_rule(guarded: bool, refresh: bool, stage: DeliveryStage, admits: bool) -> bool {
    !admits <==> !guarded || !refresh || !(stage is Fenced)
}

pub open spec fn retired_interrupt_rule(ended: bool, operation: u64, logged: Option<LoggedDelivery>, retires: bool) -> bool {
    let lost = LoggedDelivery { operation, interrupt: true, stage: DeliveryStage::RuntimeLost };
    retires <==> ended && logged == Some(lost)
}

pub open spec fn deadline_refusal_rule(blocks: bool, input: bool, changed: bool, refuses: bool) -> bool {
    !refuses <==> !blocks || (!input && !changed)
}

pub open spec fn work_change_rule(changed: bool, installs: bool, active: bool, logged: bool, valid: bool) -> bool {
    let unexplained = changed && !installs;
    !valid <==> unexplained || (installs && !(active && logged))
}

pub open spec fn admission_need_rule(installs: bool, renames: bool, input: bool, needed: bool) -> bool {
    !needed <==> !installs && !renames && !input
}

pub open spec fn private_output_rule(settlement: CapacitySettlement, output: bool, keeps: bool) -> bool {
    !keeps <==> !output || !(settlement is Private)
}

pub open spec fn held_output_rule(held: Option<HeldOutput>, settles: bool) -> bool {
    !settles <==> held == Some(HeldOutput { current: false, empty: false })
}

pub open spec fn settled_status_rule(from_current: bool, to_ready: bool, exact: bool) -> bool {
    !exact <==> !from_current || !to_ready
}

pub open spec fn replayed_message_rule(follows: bool, same_key: bool, same_agent: bool, same: bool) -> bool {
    !same <==> !follows || !same_key || !same_agent
}

}
