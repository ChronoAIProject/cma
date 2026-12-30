use cma_core_store::agent_log_reader_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_compatibility_page_size(limit: u16) {
    let actual = permits_compatibility_page(limit);
    let maximum = permits_compatibility_page(200);
    let over = permits_compatibility_page(201);
    let empty = permits_compatibility_page(0);
    assert((actual ==> 0 < limit <= 200) && maximum && !over && !empty); // checks compatibility_page_size with agent_log_reader_rules_client::check_compatibility_page_size in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_authorized_agent_end(after: u64, authorized: u64, limit: u16) {
    let actual = authorized_end(after, authorized, limit);
    let clipped = authorized_end(10, 11, 5);
    let full_page = authorized_end(10, 30, 5);
    assert(actual <= authorized && actual as int <= after as int + limit as int && clipped == 11 && full_page == 15); // checks authorized_agent_end with agent_log_reader_rules_client::check_authorized_agent_end in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_admissible_agent_range(after: i64, through: i64, captured: i64, maximum: i64) {
    let result = permits_segment_range(after, through, captured, maximum);
    let terminal = permits_segment_range(7, 7, 7, 10);
    let future = permits_segment_range(7, 8, 7, 10);
    assert((result ==> after <= through && through <= captured && through <= maximum) && terminal && !future); // checks admissible_agent_range with agent_log_reader_rules_client::check_admissible_agent_range in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_agent_active_proof() {
    let empty = needs_active_proof(true, 10, 10, 11);
    let active = needs_active_proof(true, 10, 11, 11);
    let sealed = needs_active_proof(true, 9, 10, 11);
    let disabled = needs_active_proof(false, 10, 11, 11);
    assert(empty && active && !sealed && !disabled); // checks agent_active_proof with agent_log_reader_rules_client::check_agent_active_proof in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_requested_agent_row(after: u64, end: u64, seq: u64) {
    let selected = requested_row(after, end, seq);
    let first = requested_row(9, 12, 10);
    let cursor = requested_row(9, 12, 9);
    let final_row = requested_row(9, 12, 12);
    assert((selected ==> after < seq <= end) && first && !cursor && final_row); // checks requested_agent_row with agent_log_reader_rules_client::check_requested_agent_row in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_agent_point_retry_window(after: u64, through: u64) {
    let end = shorter_point_window(after, through);
    let longer = shorter_point_window(10, 15);
    let single = shorter_point_window(10, 11);
    assert((end matches Some(end) ==> after < end < through) && longer == Some(12) && single is None); // checks agent_point_retry_window with agent_log_reader_rules_client::check_agent_point_retry_window in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_sealed_agent_prefix(after: u64, through: u64, active: u64) {
    let prefix = sealed_prefix(after, through, active);
    let sealed = sealed_prefix(10, 11, 12);
    let reaches_active = sealed_prefix(10, 12, 12);
    let empty = sealed_prefix(11, 11, 12);
    assert((prefix ==> after < through && through < active) && sealed && !reaches_active && !empty); // checks sealed_agent_prefix with agent_log_reader_rules_client::check_sealed_agent_prefix in agent_log_strand_c::compatibility_and_retry_windows_respect_both_bounds
}

pub fn check_agent_creation_lineage() {
    proof! {
        reveal_strlit("workspace");
        reveal_strlit("worktree");
        reveal_strlit("current");
    }
    let original = creation_lineage(1, "workspace", "worktree", "workspace", "worktree");
    let wrong_seq = creation_lineage(2, "workspace", "worktree", "workspace", "worktree");
    let changed = creation_lineage(1, "workspace", "current", "workspace", "worktree");
    assert(original && !wrong_seq && !changed); // checks agent_creation_lineage with agent_log_reader_rules_client::check_agent_creation_lineage in agent_log_strand_c::sealed_rows_require_the_captured_range_and_lineage
}

pub fn check_containing_agent_seal(first: i64, last: i64, ordinal: i64, active: i64, seq: i64) {
    let result = containing_seal(true, first, last, ordinal, active, seq);
    let last_row = containing_seal(true, 8, 10, 1, 2, 10);
    let foreign = containing_seal(false, 8, 10, 1, 2, 10);
    let active_seal = containing_seal(true, 8, 10, 2, 2, 10);
    assert((result ==> first <= seq <= last && ordinal < active) && last_row && !foreign && !active_seal); // checks containing_agent_seal with agent_log_reader_rules_client::check_containing_agent_seal in agent_log_strand_c::sealed_rows_require_the_captured_range_and_lineage
}

pub fn check_neighboring_agent_seals(ordinal: i64, active: i64)
    requires ordinal < active,
{
    let actual = seal_neighbors(ordinal, active);
    let first = seal_neighbors(0, 3);
    let last = seal_neighbors(2, 3);
    assert((actual.next_seal matches Some(next) ==> next < active) && first.previous is None && first.next_seal == Some(1) && last.previous == Some(1) && last.next_seal is None); // checks neighboring_agent_seals with agent_log_reader_rules_client::check_neighboring_agent_seals in agent_log_strand_c::sealed_rows_require_the_captured_range_and_lineage
}

pub fn check_legacy_agent_for_sidecars(id: &str) {
    let legacy = old_agent_for_sidecars(true, false, Some(id));
    let marked = old_agent_for_sidecars(true, true, Some(id));
    let missing = old_agent_for_sidecars(true, false, None);
    let new = old_agent_for_sidecars(false, false, Some(id));
    assert(legacy == Some(id) && marked is None && missing is None && new is None); // checks legacy_agent_for_sidecars with agent_log_reader_rules_client::check_legacy_agent_for_sidecars in agent_log_strand_c::sidecar_retention_probes_only_per_agent_collections
}

pub fn check_agent_sidecar_field() {
    proof! {
        reveal_strlit("gate");
        reveal_strlit("heads");
        reveal_strlit("projections");
        reveal_strlit("audits");
        reveal_strlit("_id");
        reveal_strlit("agent_id");
    }
    let heads = sidecar_field("heads", "gate", "heads", "projections");
    let audits = sidecar_field("audits", "gate", "heads", "projections");
    let policy = sidecar_field("gate", "gate", "heads", "projections");
    assert((heads matches Some(field) && field@ == "_id"@) && (audits matches Some(field) && field@ == "agent_id"@) && policy is None); // checks agent_sidecar_field with agent_log_reader_rules_client::check_agent_sidecar_field in agent_log_strand_c::sidecar_retention_probes_only_per_agent_collections
}

pub fn check_acknowledged_agent_audit(observed: i64, expected: i64, clean: bool, concern: bool) {
    let result = audit_batch_acknowledged(observed, expected, clean, concern);
    let full = audit_batch_acknowledged(2, 2, true, false);
    let partial = audit_batch_acknowledged(1, 2, true, false);
    let uncertain = audit_batch_acknowledged(2, 2, true, true);
    assert((result ==> observed == expected && clean && !concern) && full && !partial && !uncertain); // checks acknowledged_agent_audit with agent_log_reader_rules_client::check_acknowledged_agent_audit in agent_log_strand_c::audit_receipts_require_all_writes_and_clean_status
}

pub fn check_segment_scan_range() {
    let max = permits_segment_scan(1, 32, 32);
    let too_many = permits_segment_scan(1, 33, 32);
    let reversed = permits_segment_scan(2, 1, 32);
    let full = permits_segment_scan(i64::MIN, i64::MAX, i64::MAX);
    assert(max && !too_many && !reversed && !full); // checks segment_scan_range with agent_log_reader_rules_client::check_segment_scan_range in agent_log_strand_c::segment_scan_admission_and_source_evidence
}

pub fn check_agent_source_row() {
    let created = source_row(true, Some(1), 1, 2, true);
    let ordinary = source_row(true, Some(2), 2, 2, false);
    let alien = source_row(false, Some(2), 2, 2, true);
    let missing_creation = source_row(true, Some(1), 1, 2, false);
    assert(created is Accepted && ordinary is Accepted && alien is SequenceConflict && missing_creation is InvalidCreation); // checks agent_source_row with agent_log_reader_rules_client::check_agent_source_row in agent_log_strand_c::segment_scan_admission_and_source_evidence
}

pub fn check_segment_scan_bytes(bytes: i64, size: i64, maximum: i64) {
    let actual = charge_segment_row(bytes, size, maximum);
    let cap = charge_segment_row(7, 3, 10);
    let over = charge_segment_row(7, 4, 10);
    let document_over = charge_segment_row(0, 16_777_217, i64::MAX);
    assert((actual matches Some(total) ==> total as int == bytes as int + size as int && total <= maximum) && cap == Some(10) && over is None && document_over is None); // checks segment_scan_bytes with agent_log_reader_rules_client::check_segment_scan_bytes in agent_log_strand_c::segment_scan_admission_and_source_evidence
}

pub fn check_legacy_agent_prefix_state() {
    let current = legacy_prefix_state(10, 20, 10, 20);
    let old_revision = legacy_prefix_state(10, 19, 10, 20);
    let old_head = legacy_prefix_state(9, 20, 10, 20);
    let future_revision = legacy_prefix_state(9, 21, 10, 20);
    assert(current is Current && old_revision is Stale && old_head is Stale && future_revision is Ahead); // checks legacy_agent_prefix_state with agent_log_reader_rules_client::check_legacy_agent_prefix_state in agent_log_strand_c::legacy_integrity_prefix_matches_captured_revision_and_shape
}

pub fn check_legacy_agent_prefix_shape() {
    let valid = legacy_prefix_shape(LegacyPrefixEvidence {
        head: 0, entries: 0, bytes: 0, through: 0, history_matches: true, zero_head_hash: true,
    }, 10, 100);
    let nonzero_hash = legacy_prefix_shape(LegacyPrefixEvidence {
        head: 0, entries: 0, bytes: 0, through: 0, history_matches: true, zero_head_hash: false,
    }, 10, 100);
    let wrong_semantic_cursor = legacy_prefix_shape(LegacyPrefixEvidence {
        head: 2, entries: 2, bytes: 100, through: 1, history_matches: true, zero_head_hash: false,
    }, 10, 100);
    assert(valid && !nonzero_hash && !wrong_semantic_cursor); // checks legacy_agent_prefix_shape with agent_log_reader_rules_client::check_legacy_agent_prefix_shape in agent_log_strand_c::legacy_integrity_prefix_matches_captured_revision_and_shape
}

pub fn check_retained_turn_range(turn: u64, head: u64) {
    let result = retained_turn_in_range(turn, head);
    let zero = retained_turn_in_range(0, 10);
    let last = retained_turn_in_range(10, 10);
    let future = retained_turn_in_range(11, 10);
    assert((result ==> 0 < turn <= head) && !zero && last && !future); // checks retained_turn_range with agent_log_reader_rules_client::check_retained_turn_range in agent_log_strand_c::retained_turn_requires_its_original_start
}

pub fn check_retained_turn_evidence() {
    let original = retained_turn_start(10, true, 10, Some(10));
    let wrong_turn = retained_turn_start(10, true, 10, Some(11));
    let other = retained_turn_start(10, false, 10, Some(10));
    let wrong_seq = retained_turn_start(10, true, 11, Some(10));
    assert(original && !wrong_turn && !other && !wrong_seq); // checks retained_turn_evidence with agent_log_reader_rules_client::check_retained_turn_evidence in agent_log_strand_c::retained_turn_requires_its_original_start
}

}
