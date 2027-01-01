verus! {
pub open spec fn outbox_owner_settlement_rule(no_missing: bool, no_unresolved: bool, closed: bool) -> bool {
    closed <==> (no_missing && no_unresolved)
}
}
