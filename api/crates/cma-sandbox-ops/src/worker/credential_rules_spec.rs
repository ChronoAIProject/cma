verus! {
pub open spec fn pending_replacement_rule(operation_leased: bool, managed: bool, generation: u64, pending: u64, previous_key: Option<&str>, pending_key: &str, result: bool) -> bool {
    result == (managed && !operation_leased && generation == pending
        && (previous_key.is_none() || previous_key.unwrap()@ != pending_key@))
}
pub open spec fn credential_delivery_rule(active: bool, bound: bool, exact_pending: bool, generation: u64, pending: u64, previous_key: Option<&str>, pending_key: &str, at_is_current: bool, result: bool) -> bool {
    result == (active && bound && exact_pending && pending == generation && at_is_current
        && (previous_key.is_none() || previous_key.unwrap()@ != pending_key@))
}
pub open spec fn credential_scope_rule(pending_scope: &str, effective_scope: &str, result: bool) -> bool {
    result == (pending_scope@ == effective_scope@)
}
pub open spec fn rotation_generation_rule(generation: u64, result: Option<u64>) -> bool {
    (generation == 0 && result.is_none()) || (generation > 0 && result == Some(generation))
}
pub open spec fn credential_revision_rule(revision: u64, result: Option<u64>) -> bool {
    (revision == u64::MAX && result.is_none())
        || (revision < u64::MAX && result.is_some() && result.unwrap() as int == revision as int + 1)
}
}
