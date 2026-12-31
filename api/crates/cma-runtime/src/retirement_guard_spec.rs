use crate::indexed_deactivation_rules::{immutable_inventory_context_rule, inventory_context_rule};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn listed(entries: &[String], key: &str) -> bool {
    exists|i: int| 0 <= i < entries@.len() && (#[trigger] entries@[i])@ == key@
}

pub open spec fn valid_debit(before: &[i64; 5], operations: i64, authority: i64) -> bool {
    let ops = before@[2] as int - operations;
    let auth = before@[3] as int - authority;
    let terminal = before@[4] as int - operations;
    &&& before@[0] < i64::MAX
    &&& 0 <= ops <= i64::MAX
    &&& 0 <= auth <= i64::MAX
    &&& 0 <= terminal <= i64::MAX
}

pub open spec fn debit_counters_rule(before: &[i64; 5], operations: i64, authority: i64, result: Option<[i64; 5]>) -> bool {
    &&& (result is Some <==> valid_debit(before, operations, authority))
    &&& (result is Some ==> {
        let counters = result.unwrap()@;
        &&& counters[0] as int - before@[0] == 1
        &&& counters[1] == before@[1]
        &&& before@[2] as int - counters[2] == operations
        &&& before@[3] as int - counters[3] == authority
        &&& before@[4] as int - counters[4] == operations
    })
}

pub open spec fn post_image_rule(before: InventoryContext<'_>, after: InventoryContext<'_>, accounting: &[i64; 5], result: bool) -> bool {
    result <==> (immutable_inventory_context_rule(before, after, true)
        && after.accounting@ == accounting@
        && forall|i: int| 0 <= i < 4 ==> if i == 2 {
            after.geometry@[i] >= before.geometry@[i]
        } else {
            after.geometry@[i] == before.geometry@[i]
        })
}

pub open spec fn source_phase_rule(before: InventoryContext<'_>, current: InventoryContext<'_>, accounting: &[i64; 5], result: SourcePhase) -> bool {
    let initial = inventory_context_rule(before, current, true);
    let transitioned = post_image_rule(before, current, accounting, true);
    &&& (result is Original <==> initial)
    &&& (result is Retry <==> !initial && transitioned)
    &&& (result is Reject <==> !initial && !transitioned)
}

pub open spec fn group_action_rule(phase: SourcePhase, seen: u64, actual: &str, proof: &str, counts: (i64, i64, i64), result: GroupAction) -> bool {
    let total = counts.0 as int + counts.1 as int + counts.2 as int;
    let complete = phase is Original && seen == total && proof@ == actual@;
    let replay = phase is Retry && seen == 0;
    &&& (result is Delete <==> complete)
    &&& (result is VerifyOnly <==> replay)
    &&& (result is Reject <==> !(complete || replay))
}

pub open spec fn source_row_plan_rule(action: GroupAction, row: SourceKind, applying: bool, result: RowPlan) -> bool {
    let checking = !applying && (action is Delete || (action is VerifyOnly && row is Scope));
    let deleting = applying && action is Delete;
    let refused = action is Reject || (deleting && row is Process);
    &&& (result is Compare <==> checking)
    &&& (result is DeleteOperation <==> deleting && row is Operation)
    &&& (result is DeleteAuthority <==> deleting && row is Authority)
    &&& (result is DeleteCleanup <==> deleting && row is Cleanup)
    &&& (result is Refuse <==> refused)
    &&& (result is Keep <==> !checking && !refused && (!deleting || row is Scope))
}

pub open spec fn single_source_write_rule(changed: usize, result: bool) -> bool {
    result <==> 0 < changed < 2
}

pub open spec fn empty_rescan_rule(remaining: u64, result: bool) -> bool {
    result <==> remaining < 1
}

pub open spec fn selection_size_rule(rows: usize, records: u32, result: bool) -> bool {
    result <==> (1 <= records <= 16384 && rows as int == records as int)
}

pub open spec fn charge_source_rule(limit: ReadLimit, rows: u64, previous: usize, row: usize, result: Option<usize>) -> bool {
    let total = previous as int + row as int;
    let allowed = if limit is Scan { rows <= 262144 && total <= 268435456 } else { total <= 33554432 };
    &&& (result is Some <==> allowed)
    &&& (result is Some ==> result.unwrap() == total)
}

pub open spec fn selectable_row_rule(row: SourceKind, result: bool) -> bool {
    result <==> (row == SourceKind::Operation(2) || row == SourceKind::Cleanup(false) || row is Authority || row is Scope)
}

pub open spec fn selection_sealed_rule(operations: i64, authority: i64, computed: &str, recorded: &str, result: bool) -> bool {
    result <==> (operations != 0 && authority != 0 && computed@ == recorded@)
}

pub open spec fn classify_group_rule(resource: Option<&str>, requested: &str, result: GroupRelation) -> bool {
    let selected = resource is Some && resource->Some_0@ == requested@;
    &&& (result is Selected <==> selected)
    &&& (result is Shared <==> resource is None)
    &&& (result is Unrelated <==> resource is Some && !selected)
}

pub open spec fn retired_key_rule(entries: &[String], key: &str, result: Option<usize>) -> bool {
    &&& (result is Some <==> listed(entries, key))
    &&& (result is Some ==> result->Some_0 < entries@.len() && entries@[result->Some_0 as int]@ == key@)
    &&& (result is Some ==> forall|i: int| 0 <= i < result->Some_0 ==> (#[trigger] entries@[i])@ != key@)
}

pub open spec fn snapshot_subject_rule(sandbox: &str, expected: &str, home: &str, bound: Option<&str>, generation: u64, current: u64, removed: &[String], deleted: &[String], key: &str, result: bool) -> bool {
    result <==> (sandbox@ == expected@ && bound is Some && bound->Some_0@ == home@ && current == generation
        && (listed(removed, key) || listed(deleted, key)))
}

}
