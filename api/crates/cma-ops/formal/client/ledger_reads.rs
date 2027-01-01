use cma_ops::ledger_read_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_ledger_lookup(sandbox: &str, name: &str) {
    let plan = ledger_lookup(LedgerLookup::Workspace { sandbox, name });
    assert(plan.legacy matches Some(query) && query.id.key@ == "record.sandbox_id"@ && query.index_suffix is Some && query.index_suffix->Some_0@ == "_id"@ && query.sort_key@ == "_id"@);
    assert(plan.current.id.value@ == sandbox@ && plan.current.id.key@ == "sandbox_id"@);
    assert(plan.current.name matches Some(field) && field.value@ == name@ && field.key@ == "name"@);
    assert(plan.current.collection@ == "workspaces"@ && plan.current.index_suffix is Some && plan.current.index_suffix->Some_0@ == "_id"@ && plan.current.sort_key@ == "_id"@);
    assert(plan.legacy matches Some(query) && query.name matches Some(field) && field.key@ == "record.name"@ && field.value@ == name@);

    let direct = ledger_lookup(LedgerLookup::Id { collection: "sandboxes", id: "sbx" });
    assert(direct.legacy is None && direct.current.name is None);
    assert(direct.current.id.key@ == "_id"@ && direct.current.id.value@ == "sbx"@);
    assert(direct.current.index_suffix is None && direct.current.sort_key@ == "_id"@ && direct.current.ascending == 1);
    let worktree = ledger_lookup(LedgerLookup::Worktree { workspace: "ws", name: "main" });
    assert(worktree.current.index_suffix is None && worktree.current.sort_key@ == "_id"@ && worktree.current.ascending == 1); // checks ledger_lookup_rule as ledger-lookup with ledger_reads::check_ledger_lookup in ledger_read_boundary::ledger_lookup_preserves_both_physical_layouts
    assert(worktree.current.id.key@ == "workspace_id"@ && worktree.current.id.value@ == "ws"@);
    assert(worktree.legacy matches Some(query) && query.id.key@ == "record.workspace_id"@ && query.index_suffix is Some && query.index_suffix->Some_0@ == "_id"@ && query.sort_key@ == "_id"@);
    let agents = ledger_lookup(LedgerLookup::Agents { worktree: "wt" });
    assert(agents.current.collection@ == "agents"@ && agents.current.name is None);
    assert(agents.current.index_suffix is Some && agents.current.index_suffix->Some_0@ == "_id"@ && agents.current.sort_key@ == "_id"@);
    assert(agents.legacy matches Some(query) && query.id.key@ == "record.worktree_id"@ && query.id.value@ == "wt"@ && query.index_suffix is Some && query.index_suffix->Some_0@ == "_id"@ && query.sort_key@ == "_id"@);
}

pub fn check_ledger_cursor(read: usize, capacity: u32) {
    let first = ledger_cursor(0, 256);
    assert(first matches Some(cursor) && cursor.limit == 257); // checks ledger_cursor_rule as ledger-cursor with ledger_reads::check_ledger_cursor in ledger_read_boundary::ledger_limits_preserve_the_one_row_overrun_witness
    let full = ledger_cursor(256, 256);
    assert(full matches Some(cursor) && cursor.limit == 1 && cursor.max_seconds == 2);
    let over = ledger_cursor(257, 256);
    assert(over is None);
    let plan = ledger_cursor(read, capacity);
    assert(plan is Some <==> read as int <= capacity as int);
}

pub fn check_ledger_dependency(read: usize, capacity: u32) {
    let final_slot = ledger_next_dependency(255, 256);
    assert(final_slot == Some(256usize)); // checks ledger_dependency_rule as ledger-dependency with ledger_reads::check_ledger_dependency in ledger_read_boundary::ledger_limits_preserve_the_one_row_overrun_witness
    let exhausted = ledger_next_dependency(256, 256);
    assert(exhausted is None);
    let next = ledger_next_dependency(read, capacity);
    assert(next matches Some(count) ==> read < count && count as int <= capacity as int);
}

pub fn check_ledger_byte_charge() {
    let final_bytes = ledger_charge_bytes(10, 2, 12);
    assert(final_bytes matches LedgerByteCharge::Charged(bytes) && bytes == 12); // checks ledger_byte_charge_rule as ledger-byte-charge with ledger_reads::check_ledger_byte_charge in ledger_read_boundary::ledger_limits_preserve_the_one_row_overrun_witness
    let excess = ledger_charge_bytes(10, 3, 12);
    assert(excess matches LedgerByteCharge::OverLimit(bytes) && bytes == 13);
    let overflow = ledger_charge_bytes(usize::MAX, 1, usize::MAX);
    assert(overflow is Overflow);
}

pub fn check_ledger_selection(value: u64, other: u64) {
    let single = ledger_select_row(Some(value), None);
    assert(single == Some(value)); // checks ledger_selection_rule as ledger-selection with ledger_reads::check_ledger_selection in ledger_read_boundary::ledger_selects_only_uncontested_evidence
    let conflict = ledger_select_row(Some(value), Some(other));
    assert(conflict is None);
    let missing = ledger_select_row(None::<u64>, None);
    assert(missing is None);
}

pub fn check_ledger_digest_start(input: &[u8]) {
    let parts = ledger_digest_start(input);
    assert(parts[1]@ == input@); // checks ledger_digest_start_rule as ledger-digest-start with ledger_reads::check_ledger_digest_start in ledger_read_boundary::ledger_digest_preserves_the_input_order_and_lengths
    assert(parts[0]@ == b"chrono.runtime.ledger.collection.authority.v1\0"@);
}

pub fn check_ledger_digest_frame(context: &[u8], record: &[u8]) {
    let frame = ledger_digest_frame(context, record);
    assert(frame[0].1@ == context@); // checks ledger_digest_frame_rule as ledger-digest-frame with ledger_reads::check_ledger_digest_frame in ledger_read_boundary::ledger_digest_preserves_the_input_order_and_lengths
    assert(frame[0].0 == context@.len());
    assert(frame[1].0 == record@.len() && frame[1].1@ == record@);
}

pub fn check_ledger_read_result(digest: u8, rows: usize, bytes: usize) {
    let distinct = ledger_read_result(43u8, 3, 19);
    assert(distinct.1 == 3); // checks ledger_read_result_rule as ledger-read-result with ledger_reads::check_ledger_read_result in ledger_read_boundary::ledger_observation_preserves_digest_and_counter_order
    assert(distinct.0 == 43 && distinct.2 == 19);
    let result = ledger_read_result(digest, rows, bytes);
    assert(result.0 == digest && result.1 as int == rows as int && result.2 as int == bytes as int);
}

} // verus!
