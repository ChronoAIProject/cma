use cma_runtime::retirement_guard::*;
use cma_runtime::indexed_deactivation_rules::InventoryContext;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_debit_counters(before: &[i64; 5], operations: i64, authority: i64) {
    let result = debit_counters(before, operations, authority);
    let ok = debit_counters(&[7, 99, 8, 5, 6], 3, 2);
    let short = debit_counters(&[7, 99, 8, 5, 2], 3, 2);
    let rollover = debit_counters(&[i64::MAX, 0, 1, 1, 1], 1, 1);
    assert(ok == Some([8i64, 99, 5, 3, 3]) && short is None && rollover is None && (result is Some ==> result.unwrap()@[1] == before@[1] && result.unwrap()@[4] >= 0)); // checks debit_counters_rule with retirement_guard_client::check_debit_counters in retirement_guard::held_deactivation_boundaries
}

pub fn check_post_image(before: InventoryContext<'_>, after: InventoryContext<'_>, accounting: &[i64; 5]) {
    let result = post_image(before, after, accounting);
    let a = InventoryContext { store: b"store", generation: b"g", sandbox: b"s", home: b"h", roots: [b"a", b"b", b"c"], admission: b"fresh", accounting: &[7, 0, 3, 2, 3], geometry: &[4096, 4, 1, 10] };
    let b = InventoryContext { accounting: &[8, 0, 2, 1, 2], geometry: &[4096, 4, 2, 10], ..a };
    let ok = post_image(a,b,b.accounting);
    let same = post_image(a,a,a.accounting);
    let wrong_accounting = post_image(a,a,b.accounting);
    let less = post_image(a, InventoryContext { geometry: &[4096, 4, 0, 10], ..b }, b.accounting);
    proof {
        assert(a.accounting@[0] == 7 && b.accounting@[0] == 8);
        assert(a.geometry@.len() == 4);
        assert(a.geometry@[2] == 1);
        assert forall|i: int| 0 <= i < 4 implies (if i == 2 { b.geometry@[i] >= a.geometry@[i] } else { b.geometry@[i] == a.geometry@[i] }) by {
            assert(i == 0 || i == 1 || i == 2 || i == 3);
        }
        assert forall|i: int| 0 <= i < 4 implies (if i == 2 { a.geometry@[i] >= a.geometry@[i] } else { a.geometry@[i] == a.geometry@[i] }) by {
            assert(i == 0 || i == 1 || i == 2 || i == 3);
        }
        assert(after.geometry@.len() == 4);
        if result {
            assert((if 2 == 2 { after.geometry@[2] >= before.geometry@[2] } else { after.geometry@[2] == before.geometry@[2] }));
        }
    }
    assert(ok && !less);
    assert(!wrong_accounting && ok && !less && same && (result ==> after.geometry@[2] >= before.geometry@[2] && after.accounting@ == accounting@)); // checks post_image_rule with retirement_guard_client::check_post_image in retirement_guard::held_deactivation_boundaries
}

pub fn check_source_phase(before: InventoryContext<'_>, current: InventoryContext<'_>, accounting: &[i64; 5]) {
    let result = source_phase(before, current, accounting);
    let initial = InventoryContext { store: b"1", generation: b"2", sandbox: b"a", home: b"b", roots: [b"x", b"y", b"z"], admission: b"fresh", accounting: &[7, 0, 3, 2, 3], geometry: &[4096, 4, 1, 10] };
    let next = InventoryContext { accounting: &[8, 0, 2, 1, 2], ..initial };
    let retry = source_phase(initial, next, next.accounting);
    let stale = source_phase(initial, InventoryContext { geometry: &[4096, 5, 1, 10], ..next }, next.accounting);
    let fresh = source_phase(initial, initial, next.accounting);
    assert(fresh is Original && retry is Retry && stale is Reject && (result is Original ==> before.geometry@ == current.geometry@ && before.accounting@ == current.accounting@)); // checks source_phase_rule with retirement_guard_client::check_source_phase in retirement_guard::held_deactivation_boundaries
}

pub fn check_group_action(phase: SourcePhase, seen: u64, actual: &str, proof: &str, counts: (i64, i64, i64)) {
    let result = group_action(phase, seen, actual, proof, counts);
    let valid = group_action(SourcePhase::Original, 5, "k","k",(2,2,1));
    let bad = group_action(SourcePhase::Original, 5, "k","z",(2,2,1));
    let retry = group_action(SourcePhase::Retry, 0, "z","k",(2,2,1));
    proof { reveal_strlit("k"); reveal_strlit("z"); }
    assert(valid is Delete && bad is Reject && retry is VerifyOnly && (result is Delete ==> phase is Original && proof@ == actual@)); // checks group_action_rule with retirement_guard_client::check_group_action in retirement_guard::held_deactivation_boundaries
}

pub fn check_source_row_plan(action: GroupAction, row: SourceKind, applying: bool) {
    let result = source_row_plan(action, row, applying);
    let shared = source_row_plan(GroupAction::VerifyOnly, SourceKind::Scope, false);
    let owner = source_row_plan(GroupAction::Delete, SourceKind::Process, true);
    let held = source_row_plan(GroupAction::Delete, SourceKind::Scope, true);
    let op = source_row_plan(GroupAction::Delete, SourceKind::Operation(2), true);
    assert(shared is Compare && owner is Refuse && held is Keep && op is DeleteOperation && (result is DeleteOperation ==> row is Operation && applying && action is Delete)); // checks source_row_plan_rule with retirement_guard_client::check_source_row_plan in retirement_guard::held_deactivation_boundaries
}

pub fn check_single_source_write(changed: usize) {
    let result = single_source_write(changed);
    let zero = single_source_write(0);
    let one = single_source_write(1);
    let many = single_source_write(2);
    assert(!zero && one && !many && (result ==> changed == 1)); // checks single_source_write_rule with retirement_guard_client::check_single_source_write in retirement_guard::held_deactivation_boundaries
}

pub fn check_empty_rescan(remaining: u64) {
    let result = empty_rescan(remaining);
    let gone = empty_rescan(0);
    let live = empty_rescan(1);
    assert(gone && !live && (result ==> remaining == 0)); // checks empty_rescan_rule with retirement_guard_client::check_empty_rescan in retirement_guard::held_deactivation_boundaries
}

pub fn check_selection_size(rows: usize, records: u32) {
    let result = selection_size(rows, records);
    let limit = selection_size(16384, 16384);
    let over = selection_size(16385, 16385);
    let wrong = selection_size(4, 3);
    let empty = selection_size(0, 0);
    assert(limit && !over && !wrong && !empty && (result ==> rows == records && 0 < rows <= 16384)); // checks selection_size_rule with retirement_guard_client::check_selection_size in retirement_guard::held_deactivation_boundaries
}

pub fn check_charge_source(limit: ReadLimit, rows: u64, previous: usize, row: usize) {
    let result = charge_source(limit, rows, previous, row);
    let limit_row = charge_source(ReadLimit::Scan, 262144, 268435455, 1);
    let past = charge_source(ReadLimit::Scan, 262145, 0, 1);
    let bytes = charge_source(ReadLimit::Selection, 1, 33554432, 1);
    let wrap = charge_source(ReadLimit::Scan, 1, usize::MAX, 1);
    assert(limit_row == Some(268435456usize) && past is None && bytes is None && wrap is None && (result is Some ==> result.unwrap() as int == previous as int + row as int)); // checks charge_source_rule with retirement_guard_client::check_charge_source in retirement_guard::held_deactivation_boundaries
}

pub fn check_selectable_row(row: SourceKind) {
    let result = selectable_row(row);
    let done = selectable_row(SourceKind::Operation(2));
    let pending = selectable_row(SourceKind::Operation(1));
    let live = selectable_row(SourceKind::Process);
    let free = selectable_row(SourceKind::Cleanup(true));
    assert(done && !pending && !live && !free && (result ==> !(row is Process))); // checks selectable_row_rule with retirement_guard_client::check_selectable_row in retirement_guard::held_deactivation_boundaries
}

pub fn check_selection_sealed(operations: i64, authority: i64, computed: &str, recorded: &str) {
    let result = selection_sealed(operations, authority, computed, recorded);
    let accepted = selection_sealed(1, 1, "x", "x");
    let empty = selection_sealed(0, 1, "x", "x");
    let changed = selection_sealed(1, 1, "x", "y");
    proof { reveal_strlit("x"); reveal_strlit("y"); }
    assert(accepted && !empty && !changed && (result ==> computed@ == recorded@ && authority != 0 && operations != 0)); // checks selection_sealed_rule with retirement_guard_client::check_selection_sealed in retirement_guard::held_deactivation_boundaries
}

pub fn check_classify_group(resource: Option<&str>, requested: &str) {
    let result = classify_group(resource, requested);
    let shared = classify_group(None, "a");
    let found = classify_group(Some("a"), "a");
    let other = classify_group(Some("A"), "a");
    proof { reveal_strlit("a"); reveal_strlit("A"); }
    assert(shared is Shared && found is Selected && other is Unrelated && (result is Selected ==> resource is Some && resource->Some_0@ == requested@)); // checks classify_group_rule with retirement_guard_client::check_classify_group in retirement_guard::held_deactivation_boundaries
}

pub fn check_retired_key(entries: &[String], key: &str) {
    let result = retired_key(entries, key);
    let empty: [String; 0] = [];
    let absent = retired_key(&empty, "other");
    let names = ["first".to_owned(), "last".to_owned()];
    let found = retired_key(&names, "last");
    proof {
        assert(names@[1]@ == "last"@);
        assert(listed(&names, "last"));
    }
    assert(absent is None && found == Some(1usize) && (result is Some ==> exists|i: int| 0 <= i < entries@.len() && (#[trigger] entries@[i])@ == key@)); // checks retired_key_rule with retirement_guard_client::check_retired_key in retirement_guard::held_deactivation_boundaries
}

pub fn check_snapshot_subject(sandbox: &str, expected: &str, home: &str, bound: Option<&str>, generation: u64, current: u64, removed: &[String], deleted: &[String], key: &str) {
    let result = snapshot_subject(sandbox, expected, home, bound, generation, current, removed, deleted, key);
    let empty: [String; 0] = [];
    let names = ["agent".to_owned()];
    let hit = snapshot_subject("s","s","h",Some("h"),3,3,&empty,&names,"agent");
    let stale = snapshot_subject("s","s","h",Some("h"),3,4,&empty,&names,"agent");
    let unbound = snapshot_subject("s","s","h",None,3,3,&empty,&names,"agent");
    proof {
        assert(names@[0]@ == "agent"@);
        assert(listed(&names, "agent"));
    }
    assert(hit && !stale && !unbound && (result ==> bound is Some && bound->Some_0@ == home@ && current == generation && expected@ == sandbox@)); // checks snapshot_subject_rule with retirement_guard_client::check_snapshot_subject in retirement_guard::held_deactivation_boundaries
}

}
