use cma_core_store::agent_log_reader_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

pub fn check_bounded_read_length(used: usize, size: usize, cap: usize) {
    let total = bounded_read_bytes(used, size, cap);
    let exact = bounded_read_bytes(3, 5, 8);
    let excess = bounded_read_bytes(3, 5, 7);
    let overflow = bounded_read_bytes(usize::MAX, 1, usize::MAX);
    assert((total matches Some(sum) ==> sum as int == used as int + size as int && sum <= cap) && exact == Some(8) && excess is None && overflow is None); // checks bounded_read_length with agent_log_reader_rules_client::check_bounded_read_length in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}

pub fn check_captured_point_row() {
    let accepted = captured_point_matches(true, 9, Some(9));
    let extra = captured_point_matches(true, 9, None);
    let wrong_owner = captured_point_matches(false, 9, Some(9));
    assert(accepted && !extra && !wrong_owner); // checks captured_point_row with agent_log_reader_rules_client::check_captured_point_row in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}

pub fn check_point_proof_source() {
    let active = point_proof_source(8, 8, Some((4, 8)));
    let cached = point_proof_source(7, 8, Some((4, 7)));
    let gap = point_proof_source(6, 8, Some((4, 5)));
    assert(active is Active && cached is CachedSeal && gap is ReadSeal); // checks point_proof_source_rule with agent_log_reader_rules_client::check_point_proof_source in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}

pub fn check_preview_read_admission(expired: bool, remaining: usize) {
    let admitted = permits_preview_read(expired, remaining);
    let exact = permits_preview_read(false, 128);
    let low = permits_preview_read(false, 127);
    let late = permits_preview_read(true, 128);
    assert((admitted ==> !expired && remaining >= 128) && exact && !low && !late); // checks preview_read_admission with agent_log_reader_rules_client::check_preview_read_admission in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}

pub fn check_preview_read_capacity(remaining: usize) {
    let capacity = preview_payload_capacity(remaining);
    let empty = preview_payload_capacity(127);
    let one = preview_payload_capacity(129);
    assert((capacity > 0 ==> capacity as int + 128 == remaining) && empty == 0 && one == 1); // checks preview_read_capacity with agent_log_reader_rules_client::check_preview_read_capacity in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}

pub fn check_preview_size_binding(marker: i64, size: i64) {
    let matches = preview_size_matches(marker, size);
    let exact = preview_size_matches(321, 321);
    let inconsistent = preview_size_matches(320, 321);
    assert((matches ==> marker == size) && exact && !inconsistent); // checks preview_size_binding with agent_log_reader_rules_client::check_preview_size_binding in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}

pub fn check_segment_head_binding() {
    let valid = captured_head_matches(true, true, 5, Some(77), 5, 77);
    let old = captured_head_matches(true, true, 4, Some(77), 5, 77);
    let absent = captured_head_matches(true, true, 5, None, 5, 77);
    let foreign = captured_head_matches(true, false, 5, Some(77), 5, 77);
    assert(valid && !old && !absent && !foreign); // checks segment_head_binding with agent_log_reader_rules_client::check_segment_head_binding in agent_log_strand_c::captured_head_and_legacy_scan_retain_exact_bounds
}

pub fn check_captured_active_tail_limits() {
    let unlimited = active_tail_fits(7, 100, None);
    let exact = active_tail_fits(7, 100, Some((7, 100)));
    let excess_rows = active_tail_fits(8, 100, Some((7, 100)));
    let excess_bytes = active_tail_fits(7, 101, Some((7, 100)));
    assert(unlimited && exact && !excess_rows && !excess_bytes); // checks captured_active_tail_limits with agent_log_reader_rules_client::check_captured_active_tail_limits in agent_log_strand_c::captured_head_and_legacy_scan_retain_exact_bounds
}

pub fn check_legacy_read_cursor_limit(max_entries: u64) {
    let limit = legacy_scan_limit(max_entries);
    let small = legacy_scan_limit(10);
    let overflow = legacy_scan_limit(u64::MAX);
    assert(limit as int <= max_entries as int + 1 && small == 11 && overflow == i64::MAX); // checks legacy_read_cursor_limit with agent_log_reader_rules_client::check_legacy_read_cursor_limit in agent_log_strand_c::captured_head_and_legacy_scan_retain_exact_bounds
}

pub fn check_next_legacy_source_row() {
    let exact = next_legacy_row(3, 4, 4);
    let gap = next_legacy_row(3, 5, 5);
    let over = next_legacy_row(3, 4, 3);
    let wrapped = next_legacy_row(u64::MAX, 0, u64::MAX);
    assert(exact && !gap && !over && !wrapped); // checks next_legacy_source_row with agent_log_reader_rules_client::check_next_legacy_source_row in agent_log_strand_c::captured_head_and_legacy_scan_retain_exact_bounds
}

pub fn check_legacy_integrity_format() {
    let original = supports_legacy_integrity(1);
    let future = supports_legacy_integrity(2);
    let invalid = supports_legacy_integrity(-1);
    assert(original && !future && !invalid); // checks legacy_integrity_format with agent_log_reader_rules_client::check_legacy_integrity_format in agent_log_strand_c::legacy_integrity_record_preserves_wire_and_refusals
}

pub fn check_legacy_append_capacity(existing: (u64, usize), pending: (u64, usize), caps: (u64, usize)) {
    let result = legacy_append_fits(existing, pending, caps);
    let fits = legacy_append_fits((8, 70), (2, 30), (10, 100));
    let extra_row = legacy_append_fits((8, 70), (3, 30), (10, 100));
    let extra_byte = legacy_append_fits((8, 70), (2, 31), (10, 100));
    let overflow = legacy_append_fits((u64::MAX, 0), (1, 0), (u64::MAX, usize::MAX));
    assert((result ==> existing.0 as int + pending.0 as int <= caps.0 && existing.1 as int + pending.1 as int <= caps.1) && fits && !extra_row && !extra_byte && !overflow); // checks legacy_append_capacity with agent_log_reader_rules_client::check_legacy_append_capacity in agent_log_strand_c::legacy_integrity_carry_and_append_preserve_exact_limits
}

pub fn check_legacy_integrity_carry() {
    let same = permits_legacy_integrity_carry((9, 77, 77), (9, 77), true, true);
    let old = permits_legacy_integrity_carry((8, 77, 77), (9, 77), true, true);
    let short = permits_legacy_integrity_carry((9, 77, 76), (9, 77), true, true);
    let foreign = permits_legacy_integrity_carry((9, 77, 77), (9, 77), false, true);
    let different_conversation = permits_legacy_integrity_carry((9, 77, 77), (9, 77), true, false);
    assert(same && !old && !short && !foreign && !different_conversation); // checks legacy_integrity_carry with agent_log_reader_rules_client::check_legacy_integrity_carry in agent_log_strand_c::legacy_integrity_carry_and_append_preserve_exact_limits
}

pub fn check_legacy_tail_identity(owner: bool, sequence: u64, head: u64, quarantined: bool) {
    let row = legacy_tail_matches(owner, sequence, head, quarantined);
    let last = legacy_tail_matches(true, 77, 77, false);
    let earlier = legacy_tail_matches(true, 76, 77, false);
    let foreign = legacy_tail_matches(false, 77, 77, false);
    let marked = legacy_tail_matches(true, 77, 77, true);
    assert((row ==> owner && sequence == head && !quarantined) && last && !earlier && !foreign && !marked); // checks legacy_tail_identity with agent_log_reader_rules_client::check_legacy_tail_identity in agent_log_strand_c::legacy_integrity_accepts_only_the_tail_and_single_quarantine_match
}

pub fn check_legacy_quarantine_match_count(matched: u64) {
    let current = legacy_quarantine_matched(matched);
    let one = legacy_quarantine_matched(1);
    let none = legacy_quarantine_matched(0);
    let multiple = legacy_quarantine_matched(2);
    assert((current ==> matched == 1) && one && !none && !multiple); // checks legacy_quarantine_match_count with agent_log_reader_rules_client::check_legacy_quarantine_match_count in agent_log_strand_c::legacy_integrity_accepts_only_the_tail_and_single_quarantine_match
}

pub fn check_legacy_append_position(head: u64, offset: u64) {
    let assigned = legacy_append_sequence(head, offset);
    let after_head = legacy_append_sequence(40, 2);
    let maximum = legacy_append_sequence(u64::MAX - 2, 1);
    let overflow = legacy_append_sequence(u64::MAX - 2, 2);
    let overflow_offset = legacy_append_sequence(2, u64::MAX);
    assert((assigned matches Some(seq) ==> seq as int - head as int == offset as int + 1) && after_head == Some(43) && maximum == Some(u64::MAX) && overflow is None && overflow_offset is None); // checks legacy_append_position with agent_log_reader_rules_client::check_legacy_append_position in agent_log_strand_c::legacy_append_sequences_count_after_the_captured_head
}

pub fn check_legacy_inactivity_progress(p: &InactivityProgressShape) {
    let result = inactivity_progress_valid(p, (8, 12), (15, 90));
    let mut checkpoint = InactivityProgressShape {
        revision: 8, head: 12, through: 12, bytes: 90, lineage_matches: true,
        zero_tail: false, certified: true,
    };
    let full = inactivity_progress_valid(&checkpoint, (8, 12), (15, 90));
    checkpoint.through = 11;
    let short = inactivity_progress_valid(&checkpoint, (8, 12), (15, 90));
    checkpoint.certified = false;
    let pending = inactivity_progress_valid(&checkpoint, (8, 12), (15, 90));
    checkpoint.through = 0;
    let unexpected_tail = inactivity_progress_valid(&checkpoint, (8, 12), (15, 90));
    assert((result ==> p.lineage_matches && p.revision <= 8 && p.head <= 12 && p.bytes <= 90) && full && !short && pending && !unexpected_tail); // checks legacy_inactivity_progress with agent_log_reader_rules_client::check_legacy_inactivity_progress in agent_log_strand_c::dormant_progress_requires_an_exact_bounded_prefix
}

pub fn check_legacy_inactivity_current(stored: (u64, u64), current: (u64, u64)) {
    let result = inactivity_position_current(stored, current);
    let exact = inactivity_position_current((8, 12), (8, 12));
    let stale_revision = inactivity_position_current((7, 12), (8, 12));
    let stale_head = inactivity_position_current((8, 11), (8, 12));
    assert((result ==> stored.0 == current.0 && stored.1 == current.1) && exact && !stale_revision && !stale_head); // checks legacy_inactivity_current with agent_log_reader_rules_client::check_legacy_inactivity_current in agent_log_strand_c::dormant_progress_requires_an_exact_bounded_prefix
}

pub fn check_legacy_inactivity_page(through: u64, rows: u64, head: u64) {
    let result = inactivity_page_fits(through, rows, head);
    let exact = inactivity_page_fits(8, 4, 12);
    let empty = inactivity_page_fits(8, 0, 12);
    let over = inactivity_page_fits(8, 5, 12);
    let overflow = inactivity_page_fits(u64::MAX, 1, u64::MAX);
    assert((result ==> rows > 0 && through as int + rows as int <= head) && exact && !empty && !over && !overflow); // checks legacy_inactivity_page with agent_log_reader_rules_client::check_legacy_inactivity_page in agent_log_strand_c::dormant_page_keeps_exact_row_and_byte_bounds
}

pub fn check_legacy_inactivity_size(size: i64, maximum: usize) {
    let result = inactivity_row_size(size, maximum);
    let exact = inactivity_row_size(16_777_216, 16_777_216);
    let over = inactivity_row_size(16_777_217, 16_777_216);
    let zero = inactivity_row_size(0, 16_777_216);
    assert((result matches Some(bytes) ==> bytes as int == size && 1 <= bytes <= maximum) && exact == Some(16_777_216) && over is None && zero is None); // checks legacy_inactivity_size with agent_log_reader_rules_client::check_legacy_inactivity_size in agent_log_strand_c::dormant_page_keeps_exact_row_and_byte_bounds
}

pub fn check_publication_witness_row_count(seen: u8) {
    let permitted = publication_witness_count(seen);
    let newest = publication_witness_count(1);
    let witness = publication_witness_count(2);
    let excess = publication_witness_count(3);
    assert((permitted <==> seen <= 2) && newest && witness && !excess); // checks publication_witness_row_count with agent_log_reader_rules_client::check_publication_witness_row_count in agent_log_strand_c::publication_witness_is_bounded_and_strictly_ordered
}

pub fn check_publication_witness_order(newest: i64, witness: i64) {
    let older = publication_witness_is_older(newest, witness);
    let prior = publication_witness_is_older(8, 7);
    let duplicate = publication_witness_is_older(8, 8);
    let ahead = publication_witness_is_older(8, 9);
    assert((older <==> newest > witness) && prior && !duplicate && !ahead); // checks publication_witness_order with agent_log_reader_rules_client::check_publication_witness_order in agent_log_strand_c::publication_witness_is_bounded_and_strictly_ordered
}

pub fn check_publication_witness_owner(format: i64, owner: &str, agent: &str) {
    proof! {
        reveal_strlit("agt");
        reveal_strlit("foreign");
    }
    let valid = publication_witness_eligible(format, owner, agent);
    let current = publication_witness_eligible(2, "agt", "agt");
    let old_format = publication_witness_eligible(1, "agt", "agt");
    let foreign = publication_witness_eligible(2, "foreign", "agt");
    assert((valid <==> (format == 2 && owner@ == agent@)) && current && !old_format && !foreign); // checks publication_witness_owner with agent_log_reader_rules_client::check_publication_witness_owner in agent_log_strand_c::current_publication_binds_the_agent_and_source_position
}

pub fn check_current_publication_position(receipt_input: &PublicationPosition<'_>,
    head_input: &PublicationPosition<'_>, incarnation: &str, revision: u64, last_seq: u64) {
    proof! {
        reveal_strlit("agt");
        reveal_strlit("original");
        reveal_strlit("other");
    }
    let supplied = publication_position_matches(
        receipt_input, head_input, PublicationResultPosition { revision: Some(revision), last_seq: Some(last_seq) },
        (incarnation, revision, last_seq),
    );
    let receipt = PublicationPosition {
        agent: "agt", incarnation: "original", head_revision: 4, last_seq: 9, active_ordinal: 2,
    };
    let mut head = PublicationPosition {
        agent: "agt", incarnation: "original", head_revision: 7, last_seq: 9, active_ordinal: 2,
    };
    let current = publication_position_matches(
        &receipt, &head, PublicationResultPosition { revision: Some(5), last_seq: Some(9) },
        ("original", 5, 9),
    );
    let other_incarnation = publication_position_matches(
        &receipt, &head, PublicationResultPosition { revision: Some(5), last_seq: Some(9) },
        ("other", 5, 9),
    );
    let advanced_agent = publication_position_matches(
        &receipt, &head, PublicationResultPosition { revision: Some(5), last_seq: Some(9) },
        ("original", 5, 10),
    );
    head.head_revision = 3;
    let ahead = publication_position_matches(
        &receipt, &head, PublicationResultPosition { revision: Some(5), last_seq: Some(9) },
        ("original", 5, 9),
    );
    assert((supplied ==> receipt_input.head_revision <= head_input.head_revision && receipt_input.last_seq == head_input.last_seq && receipt_input.active_ordinal == head_input.active_ordinal && receipt_input.agent@ == head_input.agent@) && current && !other_incarnation && !advanced_agent && !ahead); // checks current_publication_position with agent_log_reader_rules_client::check_current_publication_position in agent_log_strand_c::current_publication_binds_the_agent_and_source_position
}

pub fn check_captured_active_tail_complete(next: i64, end: i64, observed: i64, stored: i64) {
    let result = active_tail_complete(next, end, observed, stored);
    let full = active_tail_complete(10, 9, 57, 57);
    let missing = active_tail_complete(9, 9, 57, 57);
    let extra = active_tail_complete(11, 9, 57, 57);
    let excess_bytes = active_tail_complete(10, 9, 58, 57);
    let wrapping = active_tail_complete(i64::MIN, i64::MAX, 0, 0);
    assert((result <==> next as int == end as int + 1 && observed == stored) && full && !missing && !extra && !excess_bytes && !wrapping); // checks captured_active_tail_complete with agent_log_reader_rules_client::check_captured_active_tail_complete in agent_log_strand_c::active_tail_requires_the_complete_range_and_measured_bytes
}

pub fn check_active_proof_position(stored: (i64, i64), captured: (i64, i64),
    same_identity: bool, equal_head: bool) {
    let result = active_proof_state(stored, captured, same_identity, equal_head);
    let exact = active_proof_state((8, 10), (8, 10), true, true);
    let prior = active_proof_state((7, 9), (8, 10), true, false);
    let conflicting_head = active_proof_state((8, 9), (8, 10), true, false);
    let future_agent = active_proof_state((7, 11), (8, 10), true, false);
    let foreign = active_proof_state((7, 9), (8, 10), false, false);
    assert(((result is Current) ==> stored == captured && same_identity && equal_head) && exact is Current && prior is Stale && conflicting_head is Corrupt && future_agent is Corrupt && foreign is Corrupt); // checks active_proof_position with agent_log_reader_rules_client::check_active_proof_position in agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
}

pub fn check_active_proof_acknowledgement(matched: u64, inserted: bool) {
    let accepted = active_proof_write_confirmed(matched, inserted);
    let replaced = active_proof_write_confirmed(1, false);
    let created = active_proof_write_confirmed(0, true);
    let missing = active_proof_write_confirmed(0, false);
    let multiple = active_proof_write_confirmed(2, false);
    assert((accepted <==> matched == 1 || inserted) && replaced && created && !missing && !multiple); // checks active_proof_acknowledgement with agent_log_reader_rules_client::check_active_proof_acknowledgement in agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
}

pub fn check_prepared_active_proof_disposition(evidence: Option<bool>) {
    let action = prepared_active_proof(evidence);
    let absent = prepared_active_proof(None);
    let matching = prepared_active_proof(Some(true));
    let mismatch = prepared_active_proof(Some(false));
    assert(((action is Retain) ==> evidence == Some(true)) && absent is Publish && matching is Retain && mismatch is Conflict); // checks prepared_active_proof_disposition with agent_log_reader_rules_client::check_prepared_active_proof_disposition in agent_log_strand_c::prepared_active_proof_preserves_existing_evidence_and_the_aggregate_fence
}

pub fn check_agent_log_gate_admission(selected: bool, fence: i64) {
    let result = gate_admission(selected, fence);
    let open = gate_admission(true, 0);
    let full = gate_admission(true, i64::MAX);
    let closed = gate_admission(false, i64::MAX);
    assert(((result is Fence) ==> selected && fence < i64::MAX) && open is Fence && full is Exhausted && closed is Closed); // checks agent_log_gate_admission with agent_log_reader_rules_client::check_agent_log_gate_admission in agent_log_strand_c::rollout_gate_preserves_admission_and_replacement_boundaries
}

pub fn check_agent_log_gate_successor(expected: i64) {
    let result = gate_successor_revision(expected);
    let first = gate_successor_revision(0);
    let last = gate_successor_revision(i64::MAX - 1);
    let existing = gate_successor_revision(-1);
    let exhausted = gate_successor_revision(i64::MAX);
    assert((result matches Some(revision) ==> revision > 0 && revision as int == expected as int + 1) && first == Some(1) && last == Some(i64::MAX) && existing is None && exhausted is None); // checks agent_log_gate_successor with agent_log_reader_rules_client::check_agent_log_gate_successor in agent_log_strand_c::rollout_gate_preserves_admission_and_replacement_boundaries
}

pub fn check_agent_log_gate_policy_guard(observed: i64, expected: i64, seed: &str, requested: &str) {
    proof! {
        reveal_strlit("");
        reveal_strlit("seed-a");
        reveal_strlit("seed-b");
    }
    let result = gate_policy_matches(observed, expected, seed, requested);
    let first = gate_policy_matches(0, 0, "", "seed-a");
    let same = gate_policy_matches(3, 3, "seed-a", "seed-a");
    let conflict = gate_policy_matches(3, 3, "seed-a", "seed-b");
    let stale = gate_policy_matches(3, 2, "", "seed-a");
    assert((result ==> observed == expected && (seed@ != ""@ ==> seed@ == requested@)) && first && same && !conflict && !stale); // checks agent_log_gate_policy_guard with agent_log_reader_rules_client::check_agent_log_gate_policy_guard in agent_log_strand_c::rollout_gate_preserves_admission_and_replacement_boundaries
}

pub fn check_agent_log_gate_write_result(matched: u64) {
    let result = gate_write_matched(matched);
    let one = gate_write_matched(1);
    let absent = gate_write_matched(0);
    let plural = gate_write_matched(2);
    assert((result ==> matched == 1) && one && !absent && !plural); // checks agent_log_gate_write_result with agent_log_reader_rules_client::check_agent_log_gate_write_result in agent_log_strand_c::rollout_gate_preserves_admission_and_replacement_boundaries
}

pub fn check_preparation_slot_selection(slots: &[PreparationSlotObservation],
    expired_then_own: &[PreparationSlotObservation], expired_then_conflict: &[PreparationSlotObservation],
    live: &[PreparationSlotObservation], expired: &[PreparationSlotObservation], now: i64, capacity: usize)
    requires
        expired_then_own@.len() == 2,
        !expired_then_own@[0].holder_matches, expired_then_own@[0].expires_at == 5,
        expired_then_own@[1].holder_matches, expired_then_own@[1].fingerprint_matches,
        expired_then_conflict@.len() == 2,
        !expired_then_conflict@[0].holder_matches, expired_then_conflict@[0].expires_at == 5,
        expired_then_conflict@[1].holder_matches, !expired_then_conflict@[1].fingerprint_matches,
        live@.len() == 1, !live@[0].holder_matches, live@[0].expires_at == 6,
        expired@.len() == 2,
        !expired@[0].holder_matches, expired@[0].expires_at == 5,
        !expired@[1].holder_matches, expired@[1].expires_at == 4,
{
    let selected = select_preparation_slot(slots, now, capacity);
    let own = select_preparation_slot(expired_then_own, 5, 2);
    let conflict = select_preparation_slot(expired_then_conflict, 5, 2);
    let first = select_preparation_slot(expired, 5, 2);
    let spare = select_preparation_slot(live, 5, 2);
    let busy = select_preparation_slot(live, 5, 1);
    assert(((selected is Append) ==> slots@.len() < capacity) && own == PreparationSlotClaim::Reclaim(1) && conflict == PreparationSlotClaim::FingerprintConflict(1) && first == PreparationSlotClaim::ReplaceExpired(0) && spare is Append && busy is Busy); // checks preparation_slot_selection with agent_log_reader_rules_client::check_preparation_slot_selection in agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
}

pub fn check_preparation_slot_expiry(now: i64) {
    let result = preparation_expiry(now);
    let expiry = preparation_expiry(7);
    let last = preparation_expiry(i64::MAX - 120_000);
    let overflow = preparation_expiry(i64::MAX - 119_999);
    assert((result matches Some(value) ==> value as int - now as int == 120_000) && expiry == Some(120_007) && last == Some(i64::MAX) && overflow is None); // checks preparation_slot_expiry with agent_log_reader_rules_client::check_preparation_slot_expiry in agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
}

pub fn check_returned_preparation_slot(observed: (&str, i64, i64),
    requested: (&str, i64, i64), fingerprint_matches: bool) {
    proof! {
        reveal_strlit("holder-a");
        reveal_strlit("holder-b");
    }
    let result = preparation_slot_matches(observed, requested, fingerprint_matches);
    let capped = preparation_slot_matches(("holder-a", 7, 80), ("holder-a", 7, 100), true);
    let exact = preparation_slot_matches(("holder-a", 7, 100), ("holder-a", 7, 100), true);
    let ahead = preparation_slot_matches(("holder-a", 7, 101), ("holder-a", 7, 100), true);
    let stale = preparation_slot_matches(("holder-a", 6, 80), ("holder-a", 7, 100), true);
    let foreign = preparation_slot_matches(("holder-b", 7, 80), ("holder-a", 7, 100), true);
    let fingerprint = preparation_slot_matches(("holder-a", 7, 80), ("holder-a", 7, 100), false);
    assert((result ==> observed.0@ == requested.0@ && observed.1 == requested.1 && observed.2 <= requested.2 && fingerprint_matches) && capped && exact && !ahead && !stale && !foreign && !fingerprint); // checks returned_preparation_slot with agent_log_reader_rules_client::check_returned_preparation_slot in agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
}

pub fn check_publication_request_bounds(key: usize, time: usize) {
    let fits = publication_request_fits(key, time);
    let end = publication_request_fits(512, 64);
    let empty = publication_request_fits(0, 64);
    let long_key = publication_request_fits(513, 0);
    let long_time = publication_request_fits(1, 65);
    assert((fits ==> 1 <= key <= 512 && time <= 64) && end && !empty && !long_key && !long_time); // checks publication_request_bounds with agent_log_reader_rules_client::check_publication_request_bounds in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn check_publication_admission_bounds(bounds: &AdmissionRecordBounds, maximum: i64) {
    let fits = publication_admission_fits(bounds, maximum);
    let mut example = AdmissionRecordBounds {
        format: 1, agent_bytes: 512, incarnation_bytes: 64, owner_bytes: 1,
        agent_revision: 0, sequence: 9,
    };
    let exact = publication_admission_fits(&example, 9);
    let beyond = publication_admission_fits(&example, 8);
    example.agent_revision = -1;
    let stale = publication_admission_fits(&example, 9);
    assert((fits ==> bounds.agent_revision >= 0 && 0 <= bounds.sequence <= maximum && bounds.format == 1 && bounds.incarnation_bytes == 64) && exact && !beyond && !stale); // checks publication_admission_bounds with agent_log_reader_rules_client::check_publication_admission_bounds in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn check_publication_admission_proofs(writer: (bool, i64), required: bool, recovery: Option<(bool, i64)>) {
    let fits = admission_gate_evidence_valid(writer, required, recovery);
    let single = admission_gate_evidence_valid((true, 1), false, None);
    let dual = admission_gate_evidence_valid((true, 1), true, Some((true, 2)));
    let missing = admission_gate_evidence_valid((true, 1), true, None);
    let wrong = admission_gate_evidence_valid((true, 1), true, Some((false, 2)));
    let zero = admission_gate_evidence_valid((true, 1), true, Some((true, 0)));
    let extra = admission_gate_evidence_valid((true, 1), false, Some((true, 2)));
    assert((fits ==> writer.0 && writer.1 > 0 && ((recovery is Some) == required)) && single && dual && !missing && !wrong && !zero && !extra); // checks publication_admission_proofs with agent_log_reader_rules_client::check_publication_admission_proofs in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn check_publication_admission_read(stored: &PublicationBinding<'_>,
    requested: &PublicationBinding<'_>, fingerprint: bool) {
    proof! {
        reveal_strlit("agt");
        reveal_strlit("other");
        reveal_strlit("creation");
        reveal_strlit("owner");
        reveal_strlit("key");
        reveal_strlit("time");
    }
    let row = PublicationBinding {
        agent: "agt", incarnation: "creation", owner: "owner", key: "key", appended_at: "time",
    };
    let foreign_row = PublicationBinding {
        agent: "other", incarnation: "creation", owner: "owner", key: "key", appended_at: "time",
    };
    let result = classify_admission_read(stored, requested, fingerprint);
    let exact = classify_admission_read(&row, &row, true);
    let foreign = classify_admission_read(&foreign_row, &row, true);
    let foreign_mismatch = classify_admission_read(&foreign_row, &row, false);
    let different_request = classify_admission_read(&row, &row, false);
    assert(((result is Current) ==> stored.agent@ == requested.agent@ && stored.owner@ == requested.owner@ && stored.key@ == requested.key@ && fingerprint) && exact is Current && foreign is Corrupt && foreign_mismatch is Corrupt && different_request is Conflict); // checks publication_admission_read with agent_log_reader_rules_client::check_publication_admission_read in agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
}

pub fn check_publication_permit_position(same: bool, captured: (u64, u64),
    observed: (u64, u64), maximum: u64) {
    let fits = publication_permit_valid(same, captured, observed, maximum);
    let exact = publication_permit_valid(true, (3, 7), (3, 7), 9);
    let advanced = publication_permit_valid(true, (3, 7), (4, 9), 9);
    let stale_revision = publication_permit_valid(true, (3, 7), (2, 9), 9);
    let stale_seq = publication_permit_valid(true, (3, 7), (3, 6), 9);
    let future_seq = publication_permit_valid(true, (3, 7), (3, 10), 9);
    let mismatch = publication_permit_valid(false, (3, 7), (3, 7), 9);
    assert((fits ==> same && observed.0 >= captured.0 && captured.1 <= observed.1 <= maximum) && exact && advanced && !stale_revision && !stale_seq && !future_seq && !mismatch); // checks publication_permit_position with agent_log_reader_rules_client::check_publication_permit_position in agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
}

pub fn check_publication_admission_gates(recovery: bool, worker: bool) {
    let gates = admission_gate_policy(recovery, worker);
    let ordinary = admission_gate_policy(false, false);
    let dual = admission_gate_policy(true, false);
    let pending = admission_gate_policy(false, true);
    assert((gates.store_recovery ==> gates.fence_recovery && gates.allow_existing) && ordinary.allow_existing && !ordinary.fence_recovery && !ordinary.store_recovery && dual.allow_existing && dual.fence_recovery && dual.store_recovery && !pending.allow_existing && pending.fence_recovery && !pending.store_recovery); // checks publication_admission_gates with agent_log_reader_rules_client::check_publication_admission_gates in agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
}

pub fn check_publication_worker_namespace(key: &str, valid: &str, incomplete: &str)
    requires
        valid.spec_bytes() == seq![112u8, 101u8, 110u8, 100u8, 105u8, 110u8, 103u8, 45u8, 119u8, 111u8, 114u8, 107u8, 101u8, 114u8, 58u8, 118u8, 49u8, 58u8],
        incomplete.spec_bytes().len() == 17,
{
    let reserved = pending_worker_key(key);
    let exact = pending_worker_key(valid);
    let missing_separator = pending_worker_key(incomplete);
    assert((reserved ==> key.spec_bytes().len() >= 18) && exact && !missing_separator); // checks publication_worker_namespace with agent_log_reader_rules_client::check_publication_worker_namespace in agent_log_strand_c::publication_admission_permits_only_the_bound_request_and_live_position
}

pub fn check_staged_record_size(size: usize) {
    let result = staged_record_fits(size);
    let exact = staged_record_fits(262_144);
    let oversized = staged_record_fits(262_145);
    assert((result ==> size <= 262_144) && exact && !oversized); // checks staged_record_size with agent_log_reader_rules_client::check_staged_record_size in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}

pub fn check_staged_batch_capacity(rows: usize, used: usize, previous: Option<usize>, size: usize) {
    let result = staged_batch_bytes(rows, used, previous, size);
    let fill = staged_batch_bytes(63, 900_000, None, 148_576);
    let too_many = staged_batch_bytes(64, 900_000, None, 148_576);
    let replace = staged_batch_bytes(64, 1_048_576, Some(200), 150);
    let too_large = staged_batch_bytes(64, 1_048_576, Some(200), 201);
    let invalid = staged_batch_bytes(1, 7, Some(8), 1);
    assert((result matches Some(bytes) ==> bytes <= 1_048_576 && (previous is None ==> rows < 64)) && fill == Some(1_048_576) && too_many is None && replace == Some(1_048_526) && too_large is None && invalid is None); // checks staged_batch_capacity with agent_log_reader_rules_client::check_staged_batch_capacity in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}

pub fn check_staged_evidence_write_kind(kind: &str) {
    proof! {
        reveal_strlit("output_change");
        reveal_strlit("output_change_v2");
    }
    let result = staged_insert_only(kind);
    let change = staged_insert_only("output_change");
    let other = staged_insert_only("output_change_v2");
    assert((result ==> kind@ == "output_change"@) && change && !other); // checks staged_evidence_write_kind with agent_log_reader_rules_client::check_staged_evidence_write_kind in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}

pub fn check_rollout_policy_bounds(groups: (usize, usize), enabled: bool, seed: usize, points: u16) {
    let fits = rollout_policy_fits(groups, enabled, seed, points);
    let full = rollout_policy_fits((32, 32), true, 0, 0);
    let excess = rollout_policy_fits((32, 33), true, 0, 0);
    let disabled = rollout_policy_fits((0, 0), false, 0, 0);
    let empty = rollout_policy_fits((0, 0), true, 0, 0);
    let no_seed = rollout_policy_fits((32, 32), true, 0, 1);
    assert((fits ==> groups.0 as int + groups.1 as int <= 64 && seed <= 128 && points <= 10_000) && full && !excess && disabled && !empty && !no_seed); // checks rollout_policy_bounds with agent_log_reader_rules_client::check_rollout_policy_bounds in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_recovery_policy(recovery: bool, owners: usize, seed: usize, points: u16) {
    let fits = rollout_cohort_fits_gate(recovery, owners, seed, points);
    let explicit = rollout_cohort_fits_gate(true, 0, 0, 0);
    let segment = rollout_cohort_fits_gate(false, 1, 1, 10_000);
    let owner = rollout_cohort_fits_gate(true, 1, 0, 0);
    let seeded = rollout_cohort_fits_gate(true, 0, 1, 0);
    let percentage = rollout_cohort_fits_gate(true, 0, 0, 1);
    assert((fits && recovery ==> owners == 0 && points == 0) && explicit && segment && !owner && !seeded && !percentage); // checks rollout_recovery_policy with agent_log_reader_rules_client::check_rollout_recovery_policy in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_selection_order(enabled: bool, explicit: bool, points: u16) {
    let selection = rollout_choice(enabled, explicit, points);
    let closed = rollout_choice(false, true, 10_000);
    let exact = rollout_choice(true, true, 10_000);
    let bucket = rollout_choice(true, false, 1);
    let refused = rollout_choice(true, false, 0);
    assert(((selection is Bucket) ==> enabled && !explicit && points != 0) && closed is Refused && exact is Selected && bucket is Bucket && refused is Refused); // checks rollout_selection_order with agent_log_reader_rules_client::check_rollout_selection_order in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_bucket_member(bucket: u16, points: u16) {
    let selected = rollout_bucket_selected(bucket, points);
    let last = rollout_bucket_selected(1919, 1920);
    let boundary = rollout_bucket_selected(1920, 1920);
    assert((selected ==> bucket < points) && last && !boundary); // checks rollout_bucket_member with agent_log_reader_rules_client::check_rollout_bucket_member in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_gate_record_shape(same: bool, format: i64, revision: i64, fence: i64) {
    let fits = rollout_gate_record_valid(same, format, revision, fence);
    let first = rollout_gate_record_valid(true, 1, 1, 0);
    let unknown = rollout_gate_record_valid(true, 2, 1, 0);
    let no_revision = rollout_gate_record_valid(true, 1, 0, 0);
    let foreign = rollout_gate_record_valid(false, 1, 1, 0);
    assert((fits ==> same && format == 1 && revision > 0 && fence >= 0) && first && !unknown && !no_revision && !foreign); // checks rollout_gate_record_shape with agent_log_reader_rules_client::check_rollout_gate_record_shape in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_gate_capacity(recovery: bool) {
    let capacity = rollout_slot_capacity(recovery);
    let segment = rollout_slot_capacity(false);
    let recovery_gate = rollout_slot_capacity(true);
    assert(1 <= capacity <= 2 && segment == 2 && recovery_gate == 1); // checks rollout_gate_capacity with agent_log_reader_rules_client::check_rollout_gate_capacity in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_stored_slot(holder: usize, digest: bool, fence: i64, issued: i64, expiry: i64) {
    let slot = rollout_slot_record_valid(holder, digest, fence, issued, expiry);
    let exact = rollout_slot_record_valid(1200, true, 1, 1, 1);
    let foreign = rollout_slot_record_valid(1200, false, 1, 1, 1);
    let future = rollout_slot_record_valid(1200, true, 2, 1, 1);
    let expired = rollout_slot_record_valid(1200, true, 1, 1, 0);
    assert((slot ==> 1 <= holder <= 1200 && digest && 1 <= fence <= issued && expiry > 0) && exact && !foreign && !future && !expired); // checks rollout_stored_slot with agent_log_reader_rules_client::check_rollout_stored_slot in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_policy_json_size(bytes: usize) {
    let fits = rollout_policy_json_fits(bytes);
    let exact = rollout_policy_json_fits(49_152);
    let oversized = rollout_policy_json_fits(49_153);
    assert((fits ==> bytes <= 49_152) && exact && !oversized); // checks rollout_policy_json_size with agent_log_reader_rules_client::check_rollout_policy_json_size in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_rollout_policy_selector(id: &str, explicit: &str, wildcard: &str)
    requires
        explicit.spec_bytes() == seq![97u8],
        explicit@ != "*"@,
        wildcard@ == "*"@,
{
    let fits = rollout_policy_id_fits(id);
    let admitted = rollout_policy_id_fits(explicit);
    let refused = rollout_policy_id_fits(wildcard);
    assert((fits ==> 1 <= id.spec_bytes().len() <= 512 && id@ != "*"@) && admitted && !refused); // checks rollout_policy_selector with agent_log_reader_rules_client::check_rollout_policy_selector in agent_log_strand_c::rollout_policy_keeps_exact_cohorts_and_slot_bounds
}

pub fn check_publication_receipt_format(format: i64, witness: Option<bool>) {
    let fits = publication_witness_valid(format, witness);
    let legacy = publication_witness_valid(1, None);
    let current = publication_witness_valid(2, Some(true));
    let old_with_witness = publication_witness_valid(1, Some(true));
    let missing = publication_witness_valid(2, None);
    let invalid = publication_witness_valid(2, Some(false));
    assert((fits && format == 2 ==> witness == Some(true)) && legacy && current && !old_with_witness && !missing && !invalid); // checks publication_receipt_format with agent_log_reader_rules_client::check_publication_receipt_format in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_publication_receipt_window(revisions: (i64, i64), sequence: (i64, i64, i64), max: i64) {
    let fits = publication_window_valid(revisions, sequence, max);
    let empty = publication_window_valid((7, 7), (5, 6, 5), 100);
    let full = publication_window_valid((7, 8), (5, 6, 69), 100);
    let too_many = publication_window_valid((7, 8), (5, 6, 70), 100);
    let skipped = publication_window_valid((7, 8), (5, 7, 69), 100);
    let stale = publication_window_valid((7, 6), (5, 6, 6), 100);
    assert((fits ==> sequence.1 as int - sequence.0 as int == 1 && 0 <= sequence.2 as int - sequence.0 as int <= 64) && empty && full && !too_many && !skipped && !stale); // checks publication_receipt_window with agent_log_reader_rules_client::check_publication_receipt_window in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_publication_receipt_head(revision: i64, ordinal: i64, predecessor: Option<bool>) {
    let fits = publication_head_valid(revision, ordinal, predecessor);
    let initial = publication_head_valid(1, 0, None);
    let later = publication_head_valid(1, 1, Some(true));
    let missing = publication_head_valid(1, 1, None);
    let invalid = publication_head_valid(1, 1, Some(false));
    let foreign = publication_head_valid(1, 0, Some(true));
    assert((fits ==> revision > 0 && ordinal >= 0 && ((predecessor is Some) == (ordinal > 0))) && initial && later && !missing && !invalid && !foreign); // checks publication_receipt_head with agent_log_reader_rules_client::check_publication_receipt_head in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_publication_receipt_source(current: (&str, &str), updated: (&str, &str),
    head: (&str, &str, i64), last: u64) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("foreign");
    }
    let fits = publication_source_matches(current, updated, head, last);
    let same = publication_source_matches(("agent","incarnation"), ("agent","incarnation"), ("agent","incarnation",8), 8);
    let wrong_creation = publication_source_matches(("agent","incarnation"), ("agent","foreign"), ("agent","incarnation",8), 8);
    let wrong_seq = publication_source_matches(("agent","incarnation"), ("agent","incarnation"), ("agent","incarnation",8), 9);
    assert((fits ==> current.0@ == updated.0@ && current.1@ == updated.1@ && head.2 as int == last as int) && same && !wrong_creation && !wrong_seq); // checks publication_receipt_source with agent_log_reader_rules_client::check_publication_receipt_source in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_publication_receipt_field(format: Option<i64>, present: bool) {
    let fits = publication_witness_field_valid(format, present);
    let legacy = publication_witness_field_valid(Some(1), false);
    let old_with_field = publication_witness_field_valid(Some(1), true);
    let current = publication_witness_field_valid(Some(2), true);
    assert((fits && format == Some(1) ==> !present) && legacy && !old_with_field && current); // checks publication_receipt_field with agent_log_reader_rules_client::check_publication_receipt_field in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_publication_receipt_first(before: i64) {
    let first = publication_first_sequence(before);
    let initial = publication_first_sequence(0);
    let final_seq = publication_first_sequence(i64::MAX - 1);
    let exhausted = publication_first_sequence(i64::MAX);
    assert((first matches Some(value) ==> value as int == before as int + 1) && initial == Some(1) && final_seq == Some(i64::MAX) && exhausted is None); // checks publication_receipt_first with agent_log_reader_rules_client::check_publication_receipt_first in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_publication_receipt_request(stored: (&str, &str, &str, &str),
    requested: (&str, &str, &str, &str), fingerprint: bool) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("key");
        reveal_strlit("time");
        reveal_strlit("other");
    }
    let fits = publication_request_matches(stored, requested, fingerprint);
    let exact = publication_request_matches(("agent","incarnation","key","time"), ("agent","incarnation","key","time"), true);
    let changed = publication_request_matches(("agent","incarnation","key","time"), ("agent","incarnation","key","other"), true);
    let wrong_fingerprint = publication_request_matches(("agent","incarnation","key","time"), ("agent","incarnation","key","time"), false);
    assert((fits ==> fingerprint && stored.1@ == requested.1@ && stored.2@ == requested.2@ && stored.3@ == requested.3@) && exact && !changed && !wrong_fingerprint); // checks publication_receipt_request with agent_log_reader_rules_client::check_publication_receipt_request in agent_log_strand_c::publication_receipt_keeps_legacy_format_and_bounded_head
}

pub fn check_reconciled_publication_coverage(receipt: &PublicationCoverage, head: &PublicationCoverage,
    incarnation: bool, seal: bool) {
    let result = publication_head_covers(receipt, head, incarnation, seal);
    let example_receipt = PublicationCoverage { agent_revision: 8, head_revision: 3, last_seq: 12, active_ordinal: 0 };
    let advanced = PublicationCoverage { agent_revision: 9, head_revision: 4, last_seq: 13, active_ordinal: 1 };
    let conflicting = PublicationCoverage { agent_revision: 9, head_revision: 3, last_seq: 13, active_ordinal: 1 };
    let exact = publication_head_covers(&example_receipt, &example_receipt, true, true);
    let bad_seal = publication_head_covers(&example_receipt, &example_receipt, true, false);
    let later = publication_head_covers(&example_receipt, &advanced, true, false);
    let mixed = publication_head_covers(&example_receipt, &conflicting, true, true);
    let foreign = publication_head_covers(&example_receipt, &advanced, false, true);
    assert((result ==> incarnation && head.head_revision >= receipt.head_revision && head.last_seq >= receipt.last_seq) && exact && !bad_seal && later && !mixed && !foreign); // checks reconciled_publication_coverage with agent_log_reader_rules_client::check_reconciled_publication_coverage in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}

pub fn check_reconciled_publication_predecessor(active: i64) {
    let result = publication_predecessor(active);
    let first = publication_predecessor(0);
    let next = publication_predecessor(1);
    let final_seg = publication_predecessor(i64::MAX);
    assert((result matches Some(prior) ==> prior as int + 1 == active as int) && first is None && next == Some(0) && (final_seg matches Some(n) && n as int == i64::MAX as int - 1)); // checks reconciled_publication_predecessor with agent_log_reader_rules_client::check_reconciled_publication_predecessor in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}

pub fn check_reconciled_publication_seal(observed: (&str, &str, i64, i64),
    expected: (&str, &str, i64, i64), digest: bool) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("foreign");
    }
    let result = publication_seal_matches(observed, expected, digest);
    let exact = publication_seal_matches(("agent","incarnation",0,4), ("agent","incarnation",0,4), true);
    let crossed = publication_seal_matches(("agent","incarnation",0,5), ("agent","incarnation",0,4), true);
    let foreign = publication_seal_matches(("agent","foreign",0,4), ("agent","incarnation",0,4), true);
    let wrong = publication_seal_matches(("agent","incarnation",0,4), ("agent","incarnation",0,4), false);
    assert((result ==> digest && observed.2 == expected.2 && observed.3 <= expected.3) && exact && !crossed && !foreign && !wrong); // checks reconciled_publication_seal with agent_log_reader_rules_client::check_reconciled_publication_seal in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}

pub fn check_reconciled_publication_result(revision: (i64, u64), last: (i64, u64),
    before: i64, count: usize, digest: bool) {
    let result = publication_result_matches(revision, last, before, count, digest);
    let empty = publication_result_matches((7,7), (8,8), 8, 0, true);
    let one = publication_result_matches((7,7), (8,8), 7, 1, true);
    let missing = publication_result_matches((7,7), (8,8), 7, 0, true);
    let altered = publication_result_matches((7,8), (8,8), 7, 1, true);
    assert((result ==> digest && revision.0 as int == revision.1 as int && last.0 as int - before as int == count as int) && empty && one && !missing && !altered); // checks reconciled_publication_result with agent_log_reader_rules_client::check_reconciled_publication_result in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}

pub fn check_reconciled_publication_row(first: i64, offset: usize, seq: u64, agent: bool) {
    let fits = publication_row_matches(first, offset, seq, agent);
    let exact = publication_row_matches(8, 2, 10, true);
    let shifted = publication_row_matches(8, 2, 9, true);
    let foreign = publication_row_matches(8, 2, 10, false);
    let overflow = publication_row_matches(i64::MAX, 1, i64::MAX as u64 + 1, true);
    assert((fits ==> agent && seq as int == first as int + offset as int) && exact && !shifted && !foreign && !overflow); // checks reconciled_publication_row with agent_log_reader_rules_client::check_reconciled_publication_row in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}

pub fn check_keyed_publication_row(before: i64, first: i64, last: i64) {
    let result = publication_is_single_row(before, first, last);
    let one = publication_is_single_row(10, 11, 11);
    let empty = publication_is_single_row(10, 11, 10);
    let two = publication_is_single_row(10, 11, 12);
    let skipped = publication_is_single_row(10, 12, 12);
    assert((result ==> first == last && last as int - before as int == 1) && one && !empty && !two && !skipped); // checks keyed_publication_row with agent_log_reader_rules_client::check_keyed_publication_row in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}

pub fn check_publication_rollover_disposition(facts: RolloverFacts) {
    let result = choose_rollover(facts);
    let early = choose_rollover(RolloverFacts {
        source: SourceFormat::Legacy, permission: RolloverPermission::Closed,
        whole_fits: false, legacy_full: true, active_fits: false,
        batch_empty: false, active_empty: false, terminal: false,
    });
    let terminal = choose_rollover(RolloverFacts {
        source: SourceFormat::Segmented, permission: RolloverPermission::Normal,
        whole_fits: true, legacy_full: false, active_fits: false,
        batch_empty: false, active_empty: false, terminal: true,
    });
    let recovery = choose_rollover(RolloverFacts {
        source: SourceFormat::Legacy, permission: RolloverPermission::LegacyRecovery,
        whole_fits: true, legacy_full: false, active_fits: true,
        batch_empty: false, active_empty: false, terminal: false,
    });
    let seal = choose_rollover(RolloverFacts {
        source: SourceFormat::Segmented, permission: RolloverPermission::Normal,
        whole_fits: true, legacy_full: false, active_fits: false,
        batch_empty: false, active_empty: false, terminal: false,
    });
    assert(((result is Seal) ==> facts.whole_fits && !facts.active_empty && !(facts.permission is Closed)) && early is Closed && terminal is Capacity && recovery is Corrupt && seal is Seal); // checks publication_rollover_disposition with agent_log_reader_rules_client::check_publication_rollover_disposition in agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
}

pub fn check_publication_capacity_bounds(current: (i64, i64), batch: (i64, i64), limits: (i64, i64)) {
    let fits = fits_capacity(current,batch,limits);
    let last = fits_capacity((9,90),(1,10),(10,100));
    let rows = fits_capacity((9,90),(2,10),(10,100));
    let bytes = fits_capacity((9,90),(1,11),(10,100));
    let overflow = fits_capacity((i64::MAX,0),(1,0),(i64::MAX,100));
    assert((fits ==> current.0 as int + batch.0 as int <= limits.0 && current.1 as int + batch.1 as int <= limits.1) && last && !rows && !bytes && !overflow); // checks publication_capacity_bounds with agent_log_reader_rules_client::check_publication_capacity_bounds in agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
}

pub fn check_publication_position_advance(input: &PublicationHeadValues, source: SourceFormat,
    batch: (i64,i64), maximum: i64) {
    let result = advance_publication_position(input,source,batch,maximum);
    let mut current = PublicationHeadValues {
        revision: 3, last_seq: 7, active_count: 2, active_bytes: 10, lifetime_bytes: 100,
    };
    let next = advance_publication_position(&current,SourceFormat::Segmented,(1,4),8);
    let refused = advance_publication_position(&current,SourceFormat::Segmented,(2,4),8);
    let legacy = advance_publication_position(&current,SourceFormat::Legacy,(1,4),8);
    current.revision = i64::MAX;
    let overflow = advance_publication_position(&current,SourceFormat::Segmented,(2,4),8);
    assert((result matches PublicationPositionDecision::Advance(values) ==> values.last_seq as int == input.last_seq as int + batch.0 as int) && (next matches PublicationPositionDecision::Advance(v) && (v.revision,v.last_seq,v.active_count,v.active_bytes,v.lifetime_bytes) == (4,8,3,14,104)) && refused is Sequence && (legacy matches PublicationPositionDecision::Advance(v) && v.revision == 1) && overflow is Corrupt); // checks publication_position_advance with agent_log_reader_rules_client::check_publication_position_advance in agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
}

pub fn check_publication_successor_position(ordinal: i64,last: i64) {
    let result = publication_seal_successor(ordinal,last);
    let next = publication_seal_successor(3,25);
    let overflow = publication_seal_successor(i64::MAX,25);
    let exhausted = publication_seal_successor(3,i64::MAX);
    assert((result matches Some((next,first)) ==> next as int == ordinal as int + 1 && first as int == last as int + 1) && next == Some((4,26)) && overflow is None && exhausted is None); // checks publication_successor_position with agent_log_reader_rules_client::check_publication_successor_position in agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
}

pub fn check_publication_source_permission(source: SourceFormat, permission: RolloverPermission, ordinal: i64) {
    let result = rollover_source_matches(source, permission, ordinal);
    let legacy = rollover_source_matches(SourceFormat::Legacy, RolloverPermission::LegacyRecovery, 0);
    let segmented = rollover_source_matches(SourceFormat::Segmented, RolloverPermission::SegmentedRecovery, 4);
    let wrong = rollover_source_matches(SourceFormat::Legacy, RolloverPermission::SegmentedRecovery, 0);
    let late = rollover_source_matches(SourceFormat::Legacy, RolloverPermission::Normal, 1);
    assert((result && source is Legacy ==> ordinal == 0 && !(permission is SegmentedRecovery)) && legacy && segmented && !wrong && !late); // checks publication_source_permission with agent_log_reader_rules_client::check_publication_source_permission in agent_log_strand_c::publication_planning_respects_rollover_order_and_checked_positions
}

pub fn check_publication_field_authority(key: &str, shadows: bool, ordinary: &str, marker: &str)
    requires
        ordinary@ == "title"@,
        ordinary.spec_bytes() == seq![116u8, 105u8, 116u8, 108u8, 101u8],
        marker.spec_bytes() == seq![97u8, 103u8, 101u8, 110u8, 116u8, 95u8, 108u8, 111u8, 103u8, 95u8],
{
    proof! {
        reveal_strlit("title");
        reveal_strlit("_id");
        reveal_strlit("document_schema_version");
        assert(marker.spec_bytes().subrange(0, 10) =~= marker.spec_bytes());
    }
    let allowed = publication_field_allowed(key, shadows);
    let extra = publication_field_allowed(ordinary, false);
    let shadow = publication_field_allowed(ordinary, true);
    let reserved = publication_field_allowed(marker, false);
    assert((allowed ==> !shadows && key@ != "_id"@ && key@ != "document_schema_version"@) && extra && !shadow && !reserved); // checks publication_field_authority with agent_log_reader_rules_client::check_publication_field_authority in agent_log_strand_c::publication_fields_keep_canonical_authority_and_exact_sequence
}

pub fn check_publication_sequence_agreement(planned: u64, supplied: i64) {
    let sequence = publication_sequence(planned, PublicationSequenceField::Int64(supplied));
    let absent = publication_sequence(7, PublicationSequenceField::Missing);
    let exact = publication_sequence(7, PublicationSequenceField::Int64(7));
    let different = publication_sequence(7, PublicationSequenceField::Int64(6));
    let non_int64 = publication_sequence(7, PublicationSequenceField::Other);
    let oversized = publication_sequence(i64::MAX as u64 + 1, PublicationSequenceField::Missing);
    assert((sequence matches Some(n) ==> n == supplied && n as int == planned as int) && absent == Some(7) && exact == Some(7) && different is None && non_int64 is None && oversized is None); // checks publication_sequence_agreement with agent_log_reader_rules_client::check_publication_sequence_agreement in agent_log_strand_c::publication_fields_keep_canonical_authority_and_exact_sequence
}

pub fn check_retained_projection_binding(format: i64, row: &ProjectionBinding<'_>,
    head: &ProjectionBinding<'_>, embedded: u64) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("evidence");
        reveal_strlit("new-evidence");
    }
    let captured = ProjectionBinding {
        agent_id: "agent", incarnation: "incarnation", evidence_generation: "evidence",
        through: 7, revision: 2,
    };
    let replaced = ProjectionBinding {
        agent_id: "agent", incarnation: "incarnation", evidence_generation: "new-evidence",
        through: 7, revision: 2,
    };
    let accepted = retained_projection_matches(format, row, head, embedded);
    let exact = retained_projection_matches(1, &captured, &captured, 7);
    let wrong_gen = retained_projection_matches(1, &replaced, &captured, 7);
    let lagged = retained_projection_matches(1, &captured, &captured, 6);
    let foreign_format = retained_projection_matches(2, &captured, &captured, 7);
    assert((accepted ==> row.evidence_generation@ == head.evidence_generation@ && row.revision == head.revision && embedded as int == head.through as int) && exact && !wrong_gen && !lagged && !foreign_format); // checks retained_projection_binding with agent_log_reader_rules_client::check_retained_projection_binding in agent_log_strand_c::projection_binding_rejects_foreign_generation_or_progress
}

pub fn check_retained_evidence_binding(format: i64, row: &ProjectionBinding<'_>,
    head: &ProjectionBinding<'_>, same_key: bool) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("evidence");
    }
    let retained = ProjectionBinding {
        agent_id: "agent", incarnation: "incarnation", evidence_generation: "evidence",
        through: 3, revision: 1,
    };
    let head_record = ProjectionBinding {
        agent_id: "agent", incarnation: "incarnation", evidence_generation: "evidence",
        through: 7, revision: 2,
    };
    let accepted = retained_evidence_matches(format, row, head, same_key);
    let original = retained_evidence_matches(1, &retained, &head_record, true);
    let exact = retained_evidence_matches(1, &head_record, &head_record, true);
    let future = retained_evidence_matches(1, &head_record, &retained, true);
    let foreign = retained_evidence_matches(1, &retained, &head_record, false);
    assert((accepted ==> same_key && row.agent_id@ == head.agent_id@ && 1 <= row.through <= head.through && 1 <= row.revision <= head.revision) && original && exact && !future && !foreign); // checks retained_evidence_binding with agent_log_reader_rules_client::check_retained_evidence_binding in agent_log_strand_c::projection_evidence_binds_exact_identity_and_bounded_progress
}

pub fn check_tool_evidence_position(turn: u64, start: u64, ordinal: u64,
    output: Option<u64>, terminal: Option<u64>, through: u64, cap: u64) {
    let allowed = tool_position_matches(turn,start,ordinal,output,terminal,through,cap);
    let exact = tool_position_matches(3,5,1,Some(7),Some(5),7,7);
    let empty = tool_position_matches(3,5,0,None,None,5,7);
    let late = tool_position_matches(3,5,1,None,Some(8),7,7);
    let at_start = tool_position_matches(3,5,1,Some(5),None,7,7);
    let ordinal_overflow = tool_position_matches(3,5,2,None,None,7,7);
    assert((allowed ==> 0 < turn < start <= through <= cap && (turn as int + ordinal as int) < start as int && (output matches Some(seq) ==> start < seq <= through) && (terminal matches Some(seq) ==> start <= seq <= through)) && exact && empty && !late && !at_start && !ordinal_overflow); // checks tool_evidence_position with agent_log_reader_rules_client::check_tool_evidence_position in agent_log_strand_c::tool_evidence_preserves_source_position_and_key
}

pub fn check_evidence_message_position(sequence: u64, turn: u64, agent: bool, through: u64) {
    let message = evidence_message_matches(sequence,turn,agent,through);
    let owner_at_start = evidence_message_matches(3,3,false,4);
    let agent_at_start = evidence_message_matches(3,3,true,4);
    let last_reply = evidence_message_matches(4,3,true,4);
    let future_reply = evidence_message_matches(5,3,true,4);
    assert((message ==> 1 <= sequence <= through && 1 <= turn <= through && (agent ==> turn < sequence)) && owner_at_start && !agent_at_start && last_reply && !future_reply); // checks evidence_message_position with agent_log_reader_rules_client::check_evidence_message_position in agent_log_strand_c::projection_payloads_require_bounded_original_positions
}

pub fn check_evidence_queue_position(sequence: u64, consumed: Option<u64>, through: u64) {
    let queued = evidence_queue_matches(sequence,consumed,through);
    let unused = evidence_queue_matches(3,None,3);
    let last_consumer = evidence_queue_matches(3,Some(4),4);
    let same = evidence_queue_matches(3,Some(3),4);
    let future = evidence_queue_matches(3,Some(5),4);
    assert((queued ==> 1 <= sequence <= through && (consumed matches Some(consumer) ==> sequence < consumer <= through)) && unused && last_consumer && !same && !future); // checks evidence_queue_position with agent_log_reader_rules_client::check_evidence_queue_position in agent_log_strand_c::projection_payloads_require_bounded_original_positions
}

pub fn check_evidence_approval_position(epoch: u64, request: Option<u64>, turn: Option<u64>, through: u64) {
    let approval = evidence_approval_matches(epoch,request,turn,through);
    let empty = evidence_approval_matches(4,None,None,4);
    let bound = evidence_approval_matches(0,Some(4),Some(1),4);
    let old = evidence_approval_matches(4,Some(4),None,4);
    let zero = evidence_approval_matches(0,Some(4),Some(0),4);
    assert((approval ==> epoch <= through && (request matches Some(entry) ==> epoch < entry <= through) && (turn matches Some(entry) ==> 1 <= entry <= through)) && empty && bound && !old && !zero); // checks evidence_approval_position with agent_log_reader_rules_client::check_evidence_approval_position in agent_log_strand_c::projection_payloads_require_bounded_original_positions
}

pub fn check_evidence_operation_position(operation: u64, sequence: u64, through: u64) {
    let allowed = evidence_operation_matches(operation,sequence,through);
    let first = evidence_operation_matches(4,4,4);
    let later = evidence_operation_matches(3,4,4);
    let before = evidence_operation_matches(4,3,4);
    let zero = evidence_operation_matches(0,4,4);
    assert((allowed ==> 1 <= operation <= sequence <= through) && first && later && !before && !zero); // checks evidence_operation_position with agent_log_reader_rules_client::check_evidence_operation_position in agent_log_strand_c::projection_payloads_require_bounded_original_positions
}

pub fn check_projection_delta_revision(source: SourceFormat, ordinal: i64, before: i64, after: i64) {
    let allowed = projection_revision_matches(source,ordinal,before,after);
    let first = projection_revision_matches(SourceFormat::Legacy,0,7,1);
    let nonfirst = projection_revision_matches(SourceFormat::Legacy,1,7,1);
    let next = projection_revision_matches(SourceFormat::Segmented,0,7,8);
    let skipped = projection_revision_matches(SourceFormat::Segmented,0,7,9);
    let overflow = projection_revision_matches(SourceFormat::Segmented,0,i64::MAX,i64::MIN);
    assert((allowed && source is Segmented ==> after as int == before as int + 1) && first && !nonfirst && next && !skipped && !overflow); // checks projection_delta_revision with agent_log_reader_rules_client::check_projection_delta_revision in agent_log_strand_c::projection_delta_requires_exact_source_and_budget
}

pub fn check_projection_delta_span(before: i64, after: i64, current: u64, next: u64, rows: i64) {
    let allowed = projection_span_matches(before,after,current,next,rows);
    let exact = projection_span_matches(4,7,4,7,3);
    let empty = projection_span_matches(4,4,4,4,0);
    let wrong_count = projection_span_matches(4,7,4,7,2);
    let wrong_result = projection_span_matches(4,7,4,6,3);
    let signed = projection_span_matches(-1,0,u64::MAX,0,1);
    assert((allowed ==> before as int == current as int && after as int == next as int && current as int + rows as int == next as int) && exact && empty && !wrong_count && !wrong_result && !signed); // checks projection_delta_span with agent_log_reader_rules_client::check_projection_delta_span in agent_log_strand_c::projection_delta_requires_exact_source_and_budget
}

pub fn check_projection_delta_evidence_count(rows: usize) {
    let fits = projection_evidence_count_fits(rows);
    let empty = projection_evidence_count_fits(0);
    let exact = projection_evidence_count_fits(320);
    let excess = projection_evidence_count_fits(321);
    assert((fits ==> rows <= 320) && empty && exact && !excess); // checks projection_delta_evidence_count with agent_log_reader_rules_client::check_projection_delta_evidence_count in agent_log_strand_c::projection_delta_requires_exact_source_and_budget
}

pub fn check_output_evidence_seek(turn: u64, ordinal: u64, stored_turn: i64, stored_ordinal: i64,
    source: u64, through: u64) {
    let fits = output_seek_matches(turn,ordinal,Some(stored_turn),Some(stored_ordinal),source,through);
    let exact = output_seek_matches(3,1,Some(3),Some(1),7,7);
    let later_head = output_seek_matches(3,1,Some(3),Some(1),7,9);
    let wrong = output_seek_matches(3,1,Some(3),Some(2),7,7);
    let missing = output_seek_matches(3,1,None,Some(1),7,7);
    let future = output_seek_matches(3,1,Some(3),Some(1),8,7);
    let unrepresentable = output_seek_matches(u64::MAX,1,None,Some(1),7,7);
    assert((fits ==> source <= through && stored_turn as int == turn as int && stored_ordinal as int == ordinal as int) && exact && later_head && !wrong && !missing && !future && unrepresentable); // checks output_evidence_seek with agent_log_reader_rules_client::check_output_evidence_seek in agent_log_strand_c::output_evidence_requires_exact_seek_fields_and_source
}

pub fn check_output_change_ordinal_bound(ordinal: u64, item: u64, span: u64,
    prior_items: u64, prior_finishes: u64, prior_deltas: u64, next_items: u64) {
    let fits = output_change_ordinal_matches(ordinal,item,span,prior_items,prior_finishes,prior_deltas,next_items);
    let first = output_change_ordinal_matches(3,1,8,3,1,2,2);
    let last = output_change_ordinal_matches(6,1,8,3,1,2,2);
    let too_early = output_change_ordinal_matches(2,1,8,3,1,2,2);
    let too_late = output_change_ordinal_matches(7,1,8,3,1,2,2);
    let outside_source = output_change_ordinal_matches(6,1,6,3,1,2,2);
    let missing_item = output_change_ordinal_matches(6,2,8,3,1,2,2);
    assert((fits ==> prior_items <= ordinal < span && ordinal as int <= prior_items as int + prior_finishes as int + prior_deltas as int && item < next_items) && first && last && !too_early && !too_late && !outside_source && !missing_item); // checks output_change_ordinal_bound with agent_log_reader_rules_client::check_output_change_ordinal_bound in agent_log_strand_c::output_change_uses_existing_item_and_bounded_ordinal
}

pub fn check_output_tool_item_transition(start: bool, finish: bool, empty_output: bool,
    open_text: bool, item: u64, prior_items: u64) {
    let allowed = output_tool_item_matches(start,finish,empty_output,open_text,item,prior_items);
    let append = output_tool_item_matches(true,false,true,false,3,3);
    let same_row_finish = output_tool_item_matches(true,true,true,false,3,3);
    let existing = output_tool_item_matches(false,true,false,true,2,3);
    let no_change = output_tool_item_matches(false,false,true,false,2,3);
    let text_open = output_tool_item_matches(true,false,true,true,3,3);
    let future_finish = output_tool_item_matches(false,true,true,false,3,3);
    assert((allowed ==> (start ==> item == prior_items && empty_output && !open_text) && (!start ==> finish && item < prior_items)) && append && same_row_finish && existing && !no_change && !text_open && !future_finish); // checks output_tool_item_transition with agent_log_reader_rules_client::check_output_tool_item_transition in agent_log_strand_c::tool_change_preserves_original_item_and_counts
}

pub fn check_output_tool_counter_transition(start: bool, finish: bool,
    before: (u64,u64,u64), after: (u64,u64,u64)) {
    let allowed = output_tool_counters_match(start,finish,before,after);
    let appended = output_tool_counters_match(true,false,(3,2,1),(4,3,1));
    let finished = output_tool_counters_match(false,true,(3,2,1),(3,2,2));
    let simultaneous = output_tool_counters_match(true,true,(3,2,1),(4,3,2));
    let unchanged = output_tool_counters_match(false,false,(3,2,1),(3,2,1));
    let missing_finish = output_tool_counters_match(true,true,(3,2,1),(4,3,1));
    let overflow = output_tool_counters_match(true,false,(u64::MAX,2,1),(0,3,1));
    assert((allowed ==> after.0 as int - before.0 as int == after.1 as int - before.1 as int && (finish ==> after.2 as int == before.2 as int + 1)) && appended && finished && simultaneous && unchanged && !missing_finish && !overflow); // checks output_tool_counter_transition with agent_log_reader_rules_client::check_output_tool_counter_transition in agent_log_strand_c::tool_change_preserves_original_item_and_counts
}

pub fn check_output_change_source_window(turn: u64, source: u64) {
    let result = output_change_window(turn,source);
    let first = output_change_window(1,2);
    let later = output_change_window(3,7);
    let turn_start = output_change_window(3,3);
    let foreign = output_change_window(4,3);
    let zero_turn = output_change_window(0,7);
    assert((result matches Some((previous, span)) ==> previous as int + 1 == source as int && turn as int + span as int == source as int) && first == Some((1,1)) && later == Some((6,4)) && turn_start is None && foreign is None && zero_turn is None); // checks output_change_source_window with agent_log_reader_rules_client::check_output_change_source_window in agent_log_strand_c::output_evidence_requires_exact_seek_fields_and_source
}

pub fn check_evidence_seek_field_shape(output_change: bool, turn: EvidenceSeekField, ordinal: EvidenceSeekField) {
    let accepted = evidence_seek_fields_match(output_change,turn,ordinal);
    let numeric = evidence_seek_fields_match(true,EvidenceSeekField::Int64,EvidenceSeekField::Int64);
    let none = evidence_seek_fields_match(false,EvidenceSeekField::Missing,EvidenceSeekField::Missing);
    let one_absent = evidence_seek_fields_match(true,EvidenceSeekField::Int64,EvidenceSeekField::Missing);
    let wrong_type = evidence_seek_fields_match(true,EvidenceSeekField::Other,EvidenceSeekField::Int64);
    let extra = evidence_seek_fields_match(false,EvidenceSeekField::Missing,EvidenceSeekField::Other);
    assert((accepted ==> (output_change ==> turn is Int64 && ordinal is Int64) && (!output_change ==> turn is Missing && ordinal is Missing)) && numeric && none && !one_absent && !wrong_type && !extra); // checks evidence_seek_field_shape with agent_log_reader_rules_client::check_evidence_seek_field_shape in agent_log_strand_c::non_output_evidence_roundtrips_without_seek_fields
}

pub fn check_projection_lag_identity(observed: (&str, &str), captured: (&str, &str)) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("foreign");
    }
    let matched = projection_lag_matches(observed,captured);
    let exact = projection_lag_matches(("agent","incarnation"),("agent","incarnation"));
    let foreign_agent = projection_lag_matches(("foreign","incarnation"),("agent","incarnation"));
    let foreign_incarnation = projection_lag_matches(("agent","foreign"),("agent","incarnation"));
    assert((matched ==> observed.0@ == captured.0@ && observed.1@ == captured.1@) && exact && !foreign_agent && !foreign_incarnation); // checks projection_lag_identity with agent_log_reader_rules_client::check_projection_lag_identity in agent_log_strand_c::projection_point_filters_keep_exact_identity
}

pub fn check_output_original_row_admission(kind: &str, stored: bool, latest_turn: Option<u64>, captured: u64) {
    proof! {
        reveal_strlit("output_change");
        reveal_strlit("turn_output");
        reveal_strlit("tool_output");
    }
    let allowed = output_original_row_allowed(kind,stored,latest_turn,captured);
    let absent = output_original_row_allowed("output_change",false,Some(8),7);
    let immutable = output_original_row_allowed("output_change",true,None,7);
    let current = output_original_row_allowed("turn_output",true,Some(7),7);
    let future = output_original_row_allowed("turn_output",true,Some(8),7);
    let mutable_tool = output_original_row_allowed("tool_output",true,Some(8),7);
    assert((allowed && stored ==> kind@ != "output_change"@ && (kind@ == "turn_output"@ ==> (latest_turn matches Some(turn) ==> turn <= captured))) && absent && !immutable && current && !future && mutable_tool); // checks output_original_row_admission with agent_log_reader_rules_client::check_output_original_row_admission in agent_log_strand_c::output_planner_preserves_immutable_rows_and_limits
}

pub fn check_output_planner_limits(writes: usize, cached: usize) {
    let allowed = output_planner_fits(writes,cached);
    let exact = output_planner_fits(192,193);
    let over_write = output_planner_fits(193,193);
    let over_cache = output_planner_fits(192,194);
    assert((allowed ==> writes <= 192 && cached <= 193) && exact && !over_write && !over_cache); // checks output_planner_limits with agent_log_reader_rules_client::check_output_planner_limits in agent_log_strand_c::output_planner_preserves_immutable_rows_and_limits
}

pub fn check_queued_source_evidence(requested: u64, row: Option<(u64, Option<u64>)>) {
    let allowed = unconsumed_queued_source(requested,row);
    let exact = unconsumed_queued_source(7,Some((7,None)));
    let consumed = unconsumed_queued_source(7,Some((7,Some(8))));
    let foreign = unconsumed_queued_source(7,Some((8,None)));
    let absent = unconsumed_queued_source(7,None);
    assert((allowed ==> row == Some((requested,None))) && exact && !consumed && !foreign && !absent); // checks queued_source_evidence with agent_log_reader_rules_client::check_queued_source_evidence in agent_log_strand_c::evidence_writes_require_original_queued_source_and_turn
}

pub fn check_retained_turn_write_authority(observed: TurnEvidenceObservation, sequence: u64, captured: u64) {
    let allowed = turn_evidence_write_allowed(observed,sequence,captured);
    let retained = turn_evidence_write_allowed(TurnEvidenceObservation::Exact,7,7);
    let new = turn_evidence_write_allowed(TurnEvidenceObservation::Missing,8,7);
    let absent = turn_evidence_write_allowed(TurnEvidenceObservation::Missing,7,7);
    let mismatch = turn_evidence_write_allowed(TurnEvidenceObservation::Mismatch,8,7);
    assert((allowed && sequence <= captured ==> observed is Exact) && retained && new && !absent && !mismatch); // checks retained_turn_write_authority with agent_log_reader_rules_client::check_retained_turn_write_authority in agent_log_strand_c::evidence_writes_require_original_queued_source_and_turn
}

pub fn check_preparation_append_binding(current_revision: u64, revision: u64, current: u64, next: u64, rows: u64) {
    let accepted = preparation_append_matches(current_revision,revision,current,next,rows);
    let unchanged = preparation_append_matches(7,7,4,4,0);
    let exact = preparation_append_matches(7,8,4,6,2);
    let stale = preparation_append_matches(7,6,4,6,2);
    let gap = preparation_append_matches(7,8,4,7,2);
    let overflow = preparation_append_matches(7,8,u64::MAX,0,1);
    assert((accepted ==> revision >= current_revision && next as int == current as int + rows as int) && unchanged && exact && !stale && !gap && !overflow); // checks preparation_append_binding with agent_log_reader_rules_client::check_preparation_append_binding in agent_log_strand_c::publication_preparation_fences_append_and_recovery
}

pub fn check_preparation_recovery_shape(empty: bool, same_conversation: bool, same_worktree: bool, ready: bool) {
    let accepted = preparation_recovery_allowed(empty,same_conversation,same_worktree,ready);
    let unchanged = preparation_recovery_allowed(true,true,true,false);
    let append = preparation_recovery_allowed(false,true,true,false);
    let changed_conversation = preparation_recovery_allowed(true,false,true,false);
    let changed_worktree = preparation_recovery_allowed(true,true,false,false);
    let ready_agent = preparation_recovery_allowed(true,true,true,true);
    assert((accepted ==> empty && same_conversation && same_worktree && !ready) && unchanged && !append && !changed_conversation && !changed_worktree && !ready_agent); // checks preparation_recovery_shape with agent_log_reader_rules_client::check_preparation_recovery_shape in agent_log_strand_c::publication_preparation_fences_append_and_recovery
}

pub fn check_preparation_lineage_binding(current: &PublicationLineage<'_>, next: &PublicationLineage<'_>) {
    proof! {
        reveal_strlit("fingerprint");
        reveal_strlit("worktree");
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("workspace");
        reveal_strlit("foreign");
    }
    let original = PublicationLineage {
        fingerprint: "fingerprint", creation_worktree: "worktree", owner: "owner",
        sandbox: "sandbox", workspace: "workspace",
    };
    let foreign = PublicationLineage {
        fingerprint: "fingerprint", creation_worktree: "worktree", owner: "foreign",
        sandbox: "sandbox", workspace: "workspace",
    };
    let accepted = preparation_lineage_matches(current,next);
    let exact = preparation_lineage_matches(&original,&original);
    let wrong = preparation_lineage_matches(&original,&foreign);
    assert((accepted ==> current.fingerprint@ == next.fingerprint@ && current.creation_worktree@ == next.creation_worktree@ && current.owner@ == next.owner@ && current.sandbox@ == next.sandbox@ && current.workspace@ == next.workspace@) && exact && !wrong); // checks preparation_lineage_binding with agent_log_reader_rules_client::check_preparation_lineage_binding in agent_log_strand_c::publication_preparation_preserves_lineage_and_generations
}

pub fn check_preparation_generation_binding(projected: (u64,u64), captured: (u64,u64)) {
    let accepted = preparation_generations_match(projected,captured);
    let both = preparation_generations_match((7,9),(7,9));
    let absent = preparation_generations_match((0,0),(0,0));
    let opened = preparation_generations_match((9,9),(7,9));
    let retired = preparation_generations_match((7,0),(7,9));
    assert((accepted ==> projected.0 == captured.0 && projected.1 == captured.1) && both && absent && !opened && !retired); // checks preparation_generation_binding with agent_log_reader_rules_client::check_preparation_generation_binding in agent_log_strand_c::publication_preparation_preserves_lineage_and_generations
}

pub fn check_admission_bson_position(revision: u64, sequence: u64) {
    let converted = admission_bson_positions(revision,sequence);
    let empty = admission_bson_positions(0,0);
    let exact = admission_bson_positions(i64::MAX as u64,17);
    let wrong_revision = admission_bson_positions(i64::MAX as u64 + 1,17);
    let wrong_sequence = admission_bson_positions(17,i64::MAX as u64 + 1);
    assert((converted matches Some((r,s)) ==> r as int == revision as int && s as int == sequence as int) && empty == Some((0,0)) && exact == Some((i64::MAX,17)) && wrong_revision is None && wrong_sequence is None); // checks admission_bson_position with agent_log_reader_rules_client::check_admission_bson_position in agent_log_strand_c::publication_admission_preserves_the_wire_record
}

pub fn check_preparation_admission_matrix(source: SourceFormat, grant: PreparationGrant, bootstrap: bool) {
    let result = classify_preparation_admission(source,grant,bootstrap);
    let missing = classify_preparation_admission(SourceFormat::Legacy,PreparationGrant::None,true);
    let activation = classify_preparation_admission(SourceFormat::Legacy,PreparationGrant::Activation,false);
    let rollover = classify_preparation_admission(SourceFormat::Legacy,PreparationGrant::Rollover,true);
    let legacy_recovery = classify_preparation_admission(SourceFormat::Legacy,PreparationGrant::Recovery,false);
    let segmented = classify_preparation_admission(SourceFormat::Segmented,PreparationGrant::None,false);
    let injected_bootstrap = classify_preparation_admission(SourceFormat::Segmented,PreparationGrant::Recovery,true);
    let segmented_recovery = classify_preparation_admission(SourceFormat::Segmented,PreparationGrant::Recovery,false);
    assert(((source is Segmented && bootstrap) ==> result is Conflict) && missing is Closed && rollover is Conflict && injected_bootstrap is Conflict && (activation matches PreparationAdmission::Permitted(p) && p is Normal) && (legacy_recovery matches PreparationAdmission::Permitted(p) && p is LegacyRecovery) && (segmented matches PreparationAdmission::Permitted(p) && p is Closed) && (segmented_recovery matches PreparationAdmission::Permitted(p) && p is SegmentedRecovery)); // checks preparation_admission_matrix with agent_log_reader_rules_client::check_preparation_admission_matrix in agent_log_strand_c::publication_preparation_respects_source_admission_matrix
}

pub fn check_publication_batch_binding(batch: (&str, &str, i64), head: (&str, &str, i64)) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("foreign");
    }
    let accepted = publication_batch_matches(batch,head);
    let exact = publication_batch_matches(("agent","incarnation",7),("agent","incarnation",7));
    let foreign_agent = publication_batch_matches(("foreign","incarnation",7),("agent","incarnation",7));
    let foreign_incarnation = publication_batch_matches(("agent","foreign",7),("agent","incarnation",7));
    let stale = publication_batch_matches(("agent","incarnation",6),("agent","incarnation",7));
    assert((accepted ==> batch.0@ == head.0@ && batch.1@ == head.1@ && batch.2 == head.2) && exact && !foreign_agent && !foreign_incarnation && !stale); // checks publication_batch_binding with agent_log_reader_rules_client::check_publication_batch_binding in agent_log_strand_c::publication_plan_rejects_foreign_batches_and_bad_seal_input
}

pub fn check_publication_seal_input(operation_bytes: usize, generic: bool, leaf_bytes: i64, count: i64) {
    let accepted = publication_seal_input_allowed(operation_bytes,generic,Some(leaf_bytes),count);
    let empty = publication_seal_input_allowed(1,true,Some(0),0);
    let exact = publication_seal_input_allowed(512,true,Some(64),2);
    let empty_operation = publication_seal_input_allowed(0,true,Some(64),2);
    let long_operation = publication_seal_input_allowed(513,true,Some(64),2);
    let wrong_type = publication_seal_input_allowed(1,false,Some(64),2);
    let short_leaves = publication_seal_input_allowed(1,true,Some(63),2);
    let overflow = publication_seal_input_allowed(1,true,Some(i64::MAX),i64::MAX);
    assert((accepted ==> generic && 1 <= operation_bytes <= 512 && leaf_bytes as int == count as int * 32) && empty && exact && !empty_operation && !long_operation && !wrong_type && !short_leaves && !overflow); // checks publication_seal_input with agent_log_reader_rules_client::check_publication_seal_input in agent_log_strand_c::publication_plan_rejects_foreign_batches_and_bad_seal_input
}

pub fn check_publication_seal_size(bytes: usize, cap: usize) {
    let accepted = publication_seal_size_fits(bytes,cap);
    let exact = publication_seal_size_fits(1_048_576,1_048_576);
    let over = publication_seal_size_fits(1_048_577,1_048_576);
    assert((accepted ==> bytes <= cap) && exact && !over); // checks publication_seal_size with agent_log_reader_rules_client::check_publication_seal_size in agent_log_strand_c::publication_plan_rejects_foreign_batches_and_bad_seal_input
}


pub fn check_publication_append_count(rows: usize, limit: usize) {
    let accepted = append_batch_size_fits(rows,limit);
    let empty = append_batch_size_fits(0,64);
    let exact = append_batch_size_fits(64,64);
    let excess = append_batch_size_fits(65,64);
    assert((accepted ==> rows <= limit) && empty && exact && !excess); // checks publication_append_count with agent_log_reader_rules_client::check_publication_append_count in agent_log_strand_c::projection_delta_requires_exact_source_and_budget
}

pub fn check_projection_head_identity(before: (&str, &str, &str), after: (&str, &str, &str)) {
    proof! {
        reveal_strlit("agent");
        reveal_strlit("incarnation");
        reveal_strlit("generation");
        reveal_strlit("foreign");
    }
    let retained = projection_head_identity_matches(before,after);
    let initial = ("agent","incarnation","generation");
    let exact = projection_head_identity_matches(initial,initial);
    let foreign_agent = projection_head_identity_matches(initial,("foreign","incarnation","generation"));
    let foreign_incarnation = projection_head_identity_matches(initial,("agent","foreign","generation"));
    let foreign_generation = projection_head_identity_matches(initial,("agent","incarnation","foreign"));
    assert((retained ==> before.0@ == after.0@ && before.1@ == after.1@ && before.2@ == after.2@) && exact && !foreign_agent && !foreign_incarnation && !foreign_generation); // checks projection_head_identity with agent_log_reader_rules_client::check_projection_head_identity in agent_log_strand_c::projection_delta_requires_exact_source_and_budget
}


pub fn check_staged_generation_fence(fence: i64) {
    let generation = staged_writer_generation(fence);
    let first = staged_writer_generation(1);
    let last = staged_writer_generation(i64::MAX);
    let zero = staged_writer_generation(0);
    let negative = staged_writer_generation(-1);
    assert((generation matches Some(g) ==> 0 < fence && g as int == fence as int) && first == Some(1) && last == Some(i64::MAX as u64) && zero is None && negative is None); // checks staged_generation_fence with agent_log_reader_rules_client::check_staged_generation_fence in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}

pub fn check_staged_source_renewal(sequence: u64) {
    let renew = staged_source_batch_due(sequence);
    let before = staged_source_batch_due(63);
    let exact = staged_source_batch_due(64);
    let after = staged_source_batch_due(65);
    let next = staged_source_batch_due(128);
    assert((renew ==> (sequence as int / 64) * 64 == sequence as int) && !before && exact && !after && next); // checks staged_source_renewal with agent_log_reader_rules_client::check_staged_source_renewal in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}


pub fn check_reconciled_publication_span(before: i64, last: i64) {
    let span = retained_publication_span(before,last);
    let empty = retained_publication_span(7,7);
    let exact = retained_publication_span(7,9);
    let reversed = retained_publication_span(7,6);
    let maximum = retained_publication_span(0,65_535);
    let overflow = retained_publication_span(0,65_536);
    let signed_overflow = retained_publication_span(i64::MIN,i64::MAX);
    assert((span matches Some((count,limit)) ==> count as int == last as int - before as int && limit >= 1 && limit >= count) && empty == Some((0,1)) && exact == Some((2,2)) && maximum == Some((65_535,65_535)) && reversed is None && overflow is None && signed_overflow is None); // checks reconciled_publication_span with agent_log_reader_rules_client::check_reconciled_publication_span in agent_log_strand_c::publication_readback_requires_exact_receipt_and_covering_head
}


pub fn check_current_publication_witness_selection(first: Option<i64>, next: i64) {
    let disposition = classify_current_publication_witness(first,next);
    let initial = classify_current_publication_witness(None,8);
    let older = classify_current_publication_witness(Some(8),7);
    let alternate = classify_current_publication_witness(Some(8),8);
    let newer = classify_current_publication_witness(Some(8),9);
    assert(((disposition is KeepFirst) ==> (first matches Some(revision) && next < revision)) && initial is Select && older is KeepFirst && alternate is Refuse && newer is Refuse); // checks current_publication_witness_selection with agent_log_reader_rules_client::check_current_publication_witness_selection in agent_log_strand_c::publication_witness_is_bounded_and_strictly_ordered
}


pub fn check_active_proof_wire_fields(owner: bool, format: i64, revision: i64, generic: bool, bytes: i64, rows: i64) {
    let valid = active_proof_wire_fields_match(owner,format,revision,generic,Some(bytes),rows);
    let exact = active_proof_wire_fields_match(true,1,1,true,Some(64),2);
    let foreign = active_proof_wire_fields_match(false,1,1,true,Some(64),2);
    let wrong_format = active_proof_wire_fields_match(true,2,1,true,Some(64),2);
    let zero_revision = active_proof_wire_fields_match(true,1,0,true,Some(64),2);
    let wrong_subtype = active_proof_wire_fields_match(true,1,1,false,Some(64),2);
    let short = active_proof_wire_fields_match(true,1,1,true,Some(63),2);
    assert((valid ==> owner && format == 1 && revision > 0 && generic && bytes as int == rows as int * 32) && exact && !foreign && !wrong_format && !zero_revision && !wrong_subtype && !short); // checks active_proof_wire_fields with agent_log_reader_rules_client::check_active_proof_wire_fields in agent_log_strand_c::active_proof_fences_the_exact_incarnation_and_strictly_older_revisions
}


pub fn check_segmented_append_position(head: i64, offset: u64, maximum: i64) {
    let next = segmented_append_sequence(head,offset,maximum);
    let first = segmented_append_sequence(0,0,100);
    let exact = segmented_append_sequence(7,1,9);
    let over = segmented_append_sequence(7,2,9);
    let overflow = segmented_append_sequence(i64::MAX,0,i64::MAX);
    assert((next matches Some(position) ==> position as int == head as int + offset as int + 1 && position <= maximum) && first == Some(1) && exact == Some(9) && over is None && overflow is None); // checks segmented_append_position with agent_log_reader_rules_client::check_segmented_append_position in agent_log_strand_c::encoded_publication_batch_checks_sequences_and_normal_rollover
}

pub fn check_normal_rollover_hint(empty: bool, whole_fits: bool, active_fits: bool) {
    let result = classify_normal_rollover(empty,whole_fits,active_fits);
    let over = classify_normal_rollover(false,false,false);
    let exact = classify_normal_rollover(false,true,true);
    let rollover = classify_normal_rollover(false,true,false);
    let absent = classify_normal_rollover(true,true,false);
    assert(((result is Rollover) ==> !empty && whole_fits && !active_fits) && over is Capacity && exact is Keep && rollover is Rollover && absent is Keep); // checks normal_rollover_hint with agent_log_reader_rules_client::check_normal_rollover_hint in agent_log_strand_c::encoded_publication_batch_checks_sequences_and_normal_rollover
}


pub fn check_captured_point_request(sequences: &[u64], head: u64) {
    let allowed = captured_point_request_allowed(sequences,head);
    let single = captured_point_request_allowed(&[7],7);
    let empty = captured_point_request_allowed(&[],7);
    let zero = captured_point_request_allowed(&[0],7);
    let beyond = captured_point_request_allowed(&[8],7);
    let repeat = captured_point_request_allowed(&[7,7],7);
    let reversed = captured_point_request_allowed(&[7,6],7);
    assert((allowed ==> 1 <= sequences@.len() <= 32 && (forall |i: int| 0 <= i < sequences@.len() ==> 1 <= #[trigger] sequences@[i] <= head) && (forall |i: int| 0 < i < sequences@.len() ==> sequences@[i-1] < #[trigger] sequences@[i])) && single && !empty && !zero && !beyond && !repeat && !reversed); // checks captured_point_request with agent_log_reader_rules_client::check_captured_point_request in agent_log_strand_c::point_and_preview_reads_enforce_authority_and_capacity
}


pub fn check_rollout_gate_fence_carry(observed: Option<i64>) {
    let fence = carried_gate_fence(observed);
    let fresh = carried_gate_fence(None);
    let existing = carried_gate_fence(Some(7));
    let exhausted = carried_gate_fence(Some(i64::MAX));
    assert((observed is Some ==> observed == Some(fence)) && fresh == 0 && existing == 7 && exhausted == i64::MAX); // checks rollout_gate_fence_carry with agent_log_reader_rules_client::check_rollout_gate_fence_carry in agent_log_strand_c::rollout_gate_preserves_admission_and_replacement_boundaries
}


pub fn check_preparation_slot_gate_kind(grant: PreparationGrant) {
    let gate = preparation_slot_gate(grant);
    let activation = preparation_slot_gate(PreparationGrant::Activation);
    let recovery = preparation_slot_gate(PreparationGrant::Recovery);
    let absent = preparation_slot_gate(PreparationGrant::None);
    let rollover = preparation_slot_gate(PreparationGrant::Rollover);
    assert(((gate is Segments) ==> grant is Activation) && activation is Segments && recovery is Recovery && absent is None && rollover is None); // checks preparation_slot_gate_kind with agent_log_reader_rules_client::check_preparation_slot_gate_kind in agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
}

pub fn check_preparation_permit_binding(gate: bool, holder: (&str, &str), fingerprint: bool) {
    proof! {
        reveal_strlit("holder");
        reveal_strlit("foreign");
    }
    let accepted = preparation_permit_matches(gate,holder,fingerprint);
    let exact = preparation_permit_matches(true,("holder","holder"),true);
    let wrong_gate = preparation_permit_matches(false,("holder","holder"),true);
    let wrong_holder = preparation_permit_matches(true,("holder","foreign"),true);
    let wrong_fingerprint = preparation_permit_matches(true,("holder","holder"),false);
    assert((accepted ==> gate && holder.0@ == holder.1@ && fingerprint) && exact && !wrong_gate && !wrong_holder && !wrong_fingerprint); // checks preparation_permit_binding with agent_log_reader_rules_client::check_preparation_permit_binding in agent_log_strand_c::preparation_slots_respect_holder_precedence_and_exact_expiry
}

}
