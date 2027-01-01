use cma_core_store::sandbox_storage::maintenance_reconciliation::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_maintenance_readback_query(id: &str) {
    let selected = maintenance_readback_query(id);
    let other = maintenance_readback_query("sbx-other");
    let ghost exact = selected.0@ == "_id"@ && selected.1@ == id@
        && other.0@ == "_id"@ && other.1@ == "sbx-other"@;
    assert(exact); // checks maintenance_readback_query_rule with maintenance_reconciliation_client::check_maintenance_readback_query in maintenance_reconciliation::readback_queries_the_original_sandbox
}

pub fn check_maintenance_readback_event() {
    let expected = 7u64;
    let other = 8u64;
    let equal = |a: &u64, b: &u64| -> (matches: bool)
        ensures matches == (*a == *b)
    { *a == *b };
    let found = maintenance_readback_event(&expected, Some(&expected), Some(19u64), equal);
    let foreign = maintenance_readback_event(&expected, Some(&other), Some(19u64), equal);
    let absent = maintenance_readback_event(&expected, None, Some(19u64), |a: &u64, b: &u64| -> bool requires false, { true });
    let without_event = maintenance_readback_event(&expected, Some(&expected), None::<u64>, equal);
    let ghost exact = found == Some(19) && foreign is None && absent is None && without_event is None;
    assert(exact); // checks maintenance_readback_event_rule with maintenance_reconciliation_client::check_maintenance_readback_event in maintenance_reconciliation::event_readback_requires_the_exact_original_aggregate
}

/// The same observed aggregate has one result.
proof fn a_readback_confirms_one_event<'a, T, W, F: Fn(&'a T, &'a T) -> bool>(
    expected: &'a T, observed: Option<&'a T>, event: Option<W>, equal: F, one: Option<W>, other: Option<W>,
)
    requires
        maintenance_readback_answers(expected, observed, equal),
        maintenance_readback_event_rule(expected, observed, event, equal, one),
        maintenance_readback_event_rule(expected, observed, event, equal, other),
    ensures
        one == other,
{
}

}
