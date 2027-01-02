verus! {

pub open spec fn account_residue_any_rule(observed: Seq<bool>, found: bool) -> bool {
    found <==> exists|i: int| 0 <= i < observed.len() && observed[i]
}

pub open spec fn account_residue_census_rule(
    records: Seq<u64>, objects: u64, homes: usize, keys: u64, key_observed: bool, clear: bool,
) -> bool {
    clear <==> (objects == 0 && homes == 0 && keys == 0 && key_observed
        && forall|i: int| 0 <= i < records.len() ==> #[trigger] records[i] == 0)
}

pub open spec fn account_namespace_absence_rule(enabled: Option<bool>, present: bool, allowed: bool) -> bool {
    allowed <==> enabled == Some(false) && !present
}

pub open spec fn namespace_matches(collection: &str, observation: &NamespaceAbsence<'_>) -> bool {
    observation.absent && observation.collection@ == collection@
}

pub open spec fn account_skip_namespace_rule(
    collection: &str, observed: Seq<NamespaceAbsence<'_>>, managed: bool, present: bool, skip: bool,
) -> bool {
    skip <==> ((managed && !present) || exists|i: int| 0 <= i < observed.len()
        && namespace_matches(collection, &#[trigger] observed[i]))
}

pub open spec fn account_record_scope_change_rule(
    inventory_equal: bool, old_homes: usize, homes: usize, old_mints: usize, mints: usize,
    changed: bool,
) -> bool {
    !changed <==> (inventory_equal && old_homes == homes && old_mints == mints)
}

pub open spec fn account_records_preflight_rule(
    released: bool, native: Option<usize>, scope_changed: bool, action: RecordPreflight,
) -> bool {
    let can_proceed = released && native == Some(0);
    &&& (action is Wait) == !can_proceed
    &&& (action is SaveScope) == (can_proceed && scope_changed)
    &&& (action is Read) == (can_proceed && !scope_changed)
}

pub open spec fn account_records_batch_rule(waiting: bool, more: bool, action: RecordBatch) -> bool {
    &&& (action is Wait) == waiting
    &&& (action is Continue) == (!waiting && more)
    &&& (action is Complete) == (!waiting && !more)
}

}
