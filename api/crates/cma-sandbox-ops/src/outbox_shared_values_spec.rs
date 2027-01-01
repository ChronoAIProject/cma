verus! {

pub open spec fn outbox_settlement_closed_rule(gate: &SettlementGate, closed: bool) -> bool {
    closed <==> gate.missing@.len() == 0 && gate.unresolved@.len() == 0
}

}
