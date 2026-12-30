use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn compatibility_page_size(limit: u16, result: bool) -> bool {
    result == (1 <= limit <= 200)
}

pub open spec fn authorized_agent_end(after: u64, authorized: u64, limit: u16, end: u64) -> bool {
    let requested = after as int + limit as int;
    &&& end <= authorized
    &&& end as int <= requested
    &&& (end == authorized || end as int == requested)
}

pub open spec fn admissible_agent_range(after: i64, through: i64, captured: i64,
    maximum: i64, result: bool) -> bool {
    let common_upper = if captured < maximum { captured } else { maximum };
    result == (after <= through <= common_upper)
}

pub open spec fn agent_active_proof(enabled: bool, after: u64, end: u64, active: u64, result: bool) -> bool {
    result == (enabled && !(end < active && after != end))
}

pub open spec fn requested_agent_row(after: u64, end: u64, seq: u64, result: bool) -> bool {
    result == (after as int + 1 <= seq <= end)
}

pub open spec fn agent_point_retry_window(after: u64, through: u64, result: Option<u64>) -> bool {
    let rows = through as int - after as int;
    if rows <= 1 {
        result is None
    } else {
        result matches Some(end) && end as int - after as int == rows / 2
    }
}

pub open spec fn sealed_agent_prefix(after: u64, through: u64, active: u64, result: bool) -> bool {
    result == (after as int + 1 <= through < active)
}

pub open spec fn agent_creation_lineage(seq: u64, workspace: &str, worktree: &str,
    expected_workspace: &str, expected_worktree: &str, result: bool) -> bool {
    result == (seq == 1 && (workspace@, worktree@) == (expected_workspace@, expected_worktree@))
}

pub open spec fn containing_agent_seal(identity: bool, first: i64, last: i64, ordinal: i64,
    active: i64, seq: i64, result: bool) -> bool {
    let offset = seq as int - first as int;
    let span = last as int - first as int;
    result == (identity && 0 <= offset <= span && ordinal < active)
}

pub open spec fn neighboring_agent_seals(ordinal: i64, active: i64, result: SealNeighbors) -> bool {
    &&& (result.previous is Some) == (ordinal > 0)
    &&& (result.previous matches Some(previous) && previous as int + 1 == ordinal)
        || (result.previous is None)
    &&& (result.next_seal is None) == (ordinal as int + 1 == active)
    &&& (result.next_seal matches Some(next) && ordinal as int + 1 == next)
        || (result.next_seal is None)
}

pub open spec fn legacy_agent_for_sidecars(legacy: bool, marked: bool, agent_id: Option<&str>, result: Option<&str>) -> bool {
    &&& (result is Some) == (legacy && !marked && agent_id is Some)
    &&& (result is Some) ==> result == agent_id
}

pub open spec fn agent_sidecar_field(name: &str, policy: &str, heads: &str,
    projections: &str, result: Option<&str>) -> bool {
    let direct = name@ == heads@ || name@ == projections@;
    let global = name@ == policy@;
    &&& (result is None) == global
    &&& (result matches Some(field) && field@ == "_id"@) == (!global && direct)
    &&& (result matches Some(field) && field@ == "agent_id"@) == (!global && !direct)
}

pub open spec fn acknowledged_agent_audit(observed: i64, expected: i64, clean: bool, concern: bool, result: bool) -> bool {
    result == ((observed, clean, concern) == (expected, true, false))
}

pub open spec fn segment_scan_range(start: i64, end: i64, maximum: i64, result: bool) -> bool {
    let distance = end as int - start as int;
    result == (0 <= distance < maximum)
}

pub open spec fn agent_source_row(owner: bool, sequence: Option<i64>, expected: i64,
    end: i64, created: bool, result: SourceRow) -> bool {
    let matches_position = owner && expected <= end && sequence == Some(expected);
    &&& (result is SequenceConflict) == !matches_position
    &&& (result is Accepted) == (matches_position && (created <==> expected == 1))
}

pub open spec fn segment_scan_bytes(bytes: i64, size: i64, maximum: i64, result: Option<i64>) -> bool {
    let total = bytes as int + size as int;
    &&& (result is Some) == (size <= 16_777_216 && i64::MIN <= total <= i64::MAX && total <= maximum)
    &&& (result matches Some(observed) ==> observed as int == total)
}

pub open spec fn legacy_agent_prefix_state(head: u64, revision: u64, captured_head: u64,
    captured_revision: u64, result: LegacyPrefixState) -> bool {
    let within = head <= captured_head && revision <= captured_revision;
    &&& (result is Ahead) == !within
    &&& (result is Current) == ((head, revision) == (captured_head, captured_revision))
}

pub open spec fn legacy_agent_prefix_shape(e: &LegacyPrefixEvidence, max_entries: u64,
    max_bytes: usize, result: bool) -> bool {
    result == (e.history_matches
        && (e.entries, e.through) == (e.head, e.head)
        && e.head <= max_entries
        && e.bytes <= max_bytes
        && (e.head == 0 ==> (e.bytes, e.zero_head_hash) == (0, true)))
}

pub open spec fn retained_turn_range(turn: u64, head: u64, result: bool) -> bool {
    result == (1 <= turn <= head)
}

pub open spec fn retained_turn_evidence(turn: u64, owner: bool, sequence: u64,
    start: Option<u64>, result: bool) -> bool {
    result == (owner && (sequence, start) == (turn, Some(turn)))
}

pub open spec fn bounded_read_length(used: usize, size: usize, cap: usize, result: Option<usize>) -> bool {
    let total = used as int + size as int;
    &&& (result is Some) == (total <= cap)
    &&& (result matches Some(value) ==> value as int == total)
}

pub open spec fn captured_point_row(owner: bool, sequence: u64, expected: Option<u64>, result: bool) -> bool {
    result == (expected matches Some(point) && point == sequence && owner)
}

pub open spec fn point_proof_source_rule(sequence: i64, active: i64,
    cached: Option<(i64, i64)>, result: PointProofSource) -> bool {
    let earlier = sequence < active;
    let cached_covers = cached matches Some((first, last)) && 0 <= sequence as int - first as int <= last as int - first as int;
    &&& (result is Active) == !earlier
    &&& (result is CachedSeal) == (earlier && cached_covers)
}

pub open spec fn preview_read_admission(expired: bool, remaining: usize, result: bool) -> bool {
    result == !(expired || remaining < 128)
}

pub open spec fn preview_read_capacity(remaining: usize, result: usize) -> bool {
    &&& (result == 0) == (remaining <= 128)
    &&& (result > 0 ==> result as int + 128 == remaining)
}

pub open spec fn preview_size_binding(marker: i64, size: i64, result: bool) -> bool {
    result == ((marker as int - size as int) == 0)
}

pub open spec fn segment_head_binding(owner: bool, incarnation: bool, revision: i64,
    sequence: Option<u64>, expected_revision: i64, expected_sequence: u64, result: bool) -> bool {
    result == ((owner, incarnation) == (true, true)
        && (revision, sequence) == (expected_revision, Some(expected_sequence)))
}

pub open spec fn captured_active_tail_limits(entries: i64, bytes: i64,
    cap: Option<(i64, i64)>, result: bool) -> bool {
    result == !(cap matches Some((max_entries, max_bytes)) && (max_entries < entries || max_bytes < bytes))
}

pub open spec fn legacy_read_cursor_limit(max_entries: u64, result: i64) -> bool {
    let with_witness = max_entries as int + 1;
    &&& result as int <= with_witness
    &&& (result as int == with_witness || result == i64::MAX)
}

pub open spec fn next_legacy_source_row(consumed: u64, sequence: u64, head: u64, result: bool) -> bool {
    result == (sequence as int - consumed as int == 1 && sequence <= head)
}

pub open spec fn legacy_integrity_format(version: i64, result: bool) -> bool {
    result == (version == 1)
}

pub open spec fn legacy_append_capacity(existing: (u64, usize), pending: (u64, usize),
    limits: (u64, usize), result: bool) -> bool {
    let (rows, bytes) = existing;
    let (added_rows, added_bytes) = pending;
    let (max_rows, max_bytes) = limits;
    result == (rows as int + added_rows as int <= max_rows && bytes as int + added_bytes as int <= max_bytes)
}

pub open spec fn legacy_integrity_carry(proof: (u64, u64, u64), current: (u64, u64),
    same_history: bool, same_conversation: bool, result: bool) -> bool {
    let (revision, head) = current;
    result == (proof == (revision, head, head) && (same_history, same_conversation) == (true, true))
}

pub open spec fn legacy_tail_identity(owner: bool, sequence: u64, head: u64,
    quarantined: bool, result: bool) -> bool {
    result == ((owner, sequence, quarantined) == (true, head, false))
}

pub open spec fn legacy_quarantine_match_count(matched: u64, result: bool) -> bool {
    result == (matched == 1)
}

pub open spec fn legacy_append_position(head: u64, offset: u64, result: Option<u64>) -> bool {
    let sequence = head as int + offset as int + 1;
    &&& (result is Some) == (sequence <= u64::MAX)
    &&& (result matches Some(assigned) ==> assigned as int == sequence)
}

pub open spec fn legacy_inactivity_progress(p: &InactivityProgressShape, current: (u64, u64),
    limits: (u64, usize), result: bool) -> bool {
    let (revision, current_head) = current;
    let (max_head, max_bytes) = limits;
    result == (p.lineage_matches
        && p.revision <= revision
        && p.head <= current_head
        && p.bytes <= max_bytes
        && p.head <= max_head
        && if p.certified {
            1 <= p.through && p.through == p.head
        } else {
            p.through <= p.head && (p.through == 0 ==> (p.bytes, p.zero_tail) == (0, true))
        })
}

pub open spec fn legacy_inactivity_current(stored: (u64, u64), current: (u64, u64),
    result: bool) -> bool {
    result == (stored == current)
}

pub open spec fn legacy_inactivity_page(through: u64, rows: u64, head: u64, result: bool) -> bool {
    result == (1 <= rows as int <= head as int - through as int)
}

pub open spec fn legacy_inactivity_size(size: i64, maximum: usize, result: Option<usize>) -> bool {
    &&& (result is Some) == (1 <= size as int <= maximum as int)
    &&& (result matches Some(bytes) ==> bytes as int == size as int)
}

pub open spec fn publication_witness_row_count(seen: u8, result: bool) -> bool {
    result == (seen <= 2)
}

pub open spec fn publication_witness_order(newest: i64, witness: i64, result: bool) -> bool {
    result == (newest as int - witness as int > 0)
}

pub open spec fn publication_witness_owner(format: i64, owner: &str, agent: &str,
    accepted: bool) -> bool {
    accepted == (format == 2 && owner@ == agent@)
}

pub open spec fn current_publication_position(receipt: &PublicationPosition<'_>,
    head: &PublicationPosition<'_>, result: PublicationResultPosition,
    agent: (&str, u64, u64), accepted: bool) -> bool {
    let (incarnation, revision, last_seq) = agent;
    accepted == (receipt.agent@ == head.agent@
        && (receipt.incarnation@, head.incarnation@) == (incarnation@, incarnation@)
        && (receipt.last_seq, receipt.active_ordinal) == (head.last_seq, head.active_ordinal)
        && receipt.head_revision <= head.head_revision
        && (result.revision, result.last_seq) == (Some(revision), Some(last_seq)))
}

pub open spec fn captured_active_tail_complete(next: i64, end: i64, observed: i64, stored: i64,
    result: bool) -> bool {
    result == (next as int - end as int == 1 && observed == stored)
}

pub open spec fn active_proof_position(stored: (i64, i64), captured: (i64, i64),
    same_identity: bool, equal_head: bool, result: ActiveProofState) -> bool {
    let (head, agent) = stored;
    let (max_head, max_agent) = captured;
    let eligible = same_identity && head <= max_head && agent <= max_agent
        && (head == max_head ==> equal_head);
    &&& (result is Corrupt) == !eligible
    &&& (result is Current) == (eligible && stored == captured)
}

pub open spec fn active_proof_acknowledgement(matched: u64, inserted: bool, result: bool) -> bool {
    result == (inserted || matched == 1)
}

pub open spec fn prepared_active_proof_disposition(existing_matches: Option<bool>,
    result: PreparedActiveProof) -> bool {
    &&& (result is Publish) == (existing_matches is None)
    &&& (result is Conflict) == (existing_matches == Some(false))
    &&& (result is Retain) == (existing_matches == Some(true))
}

pub open spec fn agent_log_gate_admission(selected: bool, fence: i64, result: GateAdmission) -> bool {
    &&& (result is Fence) == (selected && fence < i64::MAX)
    &&& (result is Closed) == !selected
    &&& (result is Exhausted) == (selected && fence == i64::MAX)
}

pub open spec fn agent_log_gate_successor(expected: i64, result: Option<i64>) -> bool {
    let next = expected as int + 1;
    &&& (result is Some) == (0 < next <= i64::MAX)
    &&& (result matches Some(revision) ==> revision as int == next)
}

pub open spec fn agent_log_gate_policy_guard(observed: i64, expected: i64, seed: &str,
    requested: &str, result: bool) -> bool {
    result == ((observed, if seed@ == ""@ { requested@ } else { seed@ })
        == (expected, requested@))
}

pub open spec fn agent_log_gate_write_result(matched: u64, result: bool) -> bool {
    result == (matched == 1)
}

pub open spec fn first_preparation_holder(slots: Seq<PreparationSlotObservation>, index: usize) -> bool {
    &&& index < slots.len()
    &&& slots[index as int].holder_matches
    &&& forall |i: int| 0 <= i < index ==> !(#[trigger] slots[i]).holder_matches
}

pub open spec fn first_expired_slot(slots: Seq<PreparationSlotObservation>, now: i64, index: usize) -> bool {
    &&& index < slots.len()
    &&& slots[index as int].expires_at <= now
    &&& forall |i: int| 0 <= i < index ==> (#[trigger] slots[i]).expires_at > now
}

pub open spec fn preparation_slot_selection(slots: Seq<PreparationSlotObservation>,
    now: i64, capacity: usize, result: PreparationSlotClaim) -> bool {
    let no_holder = forall |i: int| 0 <= i < slots.len() ==> !(#[trigger] slots[i]).holder_matches;
    let all_live = forall |i: int| 0 <= i < slots.len() ==> (#[trigger] slots[i]).expires_at > now;
    match result {
        PreparationSlotClaim::Reclaim(index) => first_preparation_holder(slots, index)
            && slots[index as int].fingerprint_matches,
        PreparationSlotClaim::FingerprintConflict(index) => first_preparation_holder(slots, index)
            && !slots[index as int].fingerprint_matches,
        PreparationSlotClaim::ReplaceExpired(index) => no_holder && first_expired_slot(slots, now, index),
        PreparationSlotClaim::Append => no_holder && all_live && slots.len() < capacity,
        PreparationSlotClaim::Busy => no_holder && all_live && slots.len() >= capacity,
    }
}

pub open spec fn preparation_slot_expiry(now: i64, result: Option<i64>) -> bool {
    let expiry = now as int + 120_000;
    &&& (result is None) == (expiry > i64::MAX)
    &&& (result matches Some(value) ==> value as int == expiry)
}

pub open spec fn returned_preparation_slot(observed: (&str, i64, i64),
    requested: (&str, i64, i64), fingerprint_matches: bool, result: bool) -> bool {
    result == (fingerprint_matches
        && (observed.0@, observed.1) == (requested.0@, requested.1)
        && requested.2 as int - observed.2 as int >= 0)
}

pub open spec fn publication_request_bounds(key_bytes: usize, time_bytes: usize, result: bool) -> bool {
    result == (1 <= key_bytes <= 512 && time_bytes <= 64)
}

pub open spec fn publication_admission_bounds(bounds: &AdmissionRecordBounds,
    max_sequence: i64, result: bool) -> bool {
    let revision_delta = bounds.agent_revision as int;
    let remaining = max_sequence as int - bounds.sequence as int;
    result == ((bounds.format, bounds.incarnation_bytes) == (1, 64)
        && 1 <= bounds.agent_bytes <= 512 && 1 <= bounds.owner_bytes <= 512
        && revision_delta >= 0 && bounds.sequence >= 0 && remaining >= 0)
}

pub open spec fn publication_admission_proofs(writer: (bool, i64), recovery_required: bool,
    recovery: Option<(bool, i64)>, result: bool) -> bool {
    let shape = (recovery is Some) == recovery_required;
    let recovery_bound = recovery matches Some((gate, revision)) ==> gate && revision > 0;
    result == (writer.0 && writer.1 > 0 && shape && recovery_bound)
}

pub open spec fn publication_admission_read(stored: &PublicationBinding<'_>,
    requested: &PublicationBinding<'_>, fingerprint: bool, result: AdmissionRead) -> bool {
    let owned = (stored.agent@, stored.incarnation@, stored.owner@, stored.key@)
        == (requested.agent@, requested.incarnation@, requested.owner@, requested.key@);
    &&& (result is Corrupt) == !owned
    &&& (result is Current) == (owned && fingerprint && stored.appended_at@ == requested.appended_at@)
}

pub open spec fn publication_permit_position(same_operation: bool, captured: (u64, u64),
    observed: (u64, u64), max_sequence: u64, result: bool) -> bool {
    let revision_delta = observed.0 as int - captured.0 as int;
    let sequence_delta = observed.1 as int - captured.1 as int;
    result == (same_operation && revision_delta >= 0 && sequence_delta >= 0
        && observed.0 as int <= i64::MAX && observed.1 <= max_sequence)
}

pub open spec fn publication_admission_gates(recovery: bool, pending_worker: bool,
    result: AdmissionGatePolicy) -> bool {
    if pending_worker {
        (result.allow_existing, result.fence_recovery, result.store_recovery) == (false, true, false)
    } else {
        (result.allow_existing, result.fence_recovery, result.store_recovery) == (true, recovery, recovery)
    }
}

pub open spec fn publication_worker_namespace(key: &str, result: bool) -> bool {
    let prefix = PENDING_WORKER_PREFIX_BYTES@;
    let bytes = key.spec_bytes();
    result == (bytes.len() >= prefix.len()
        && forall |i: int| 0 <= i < prefix.len() ==> bytes[i] == #[trigger] prefix[i])
}

pub open spec fn staged_record_size(size: usize, result: bool) -> bool {
    result == (size <= 262_144)
}

pub open spec fn staged_batch_capacity(rows: usize, used: usize, previous: Option<usize>,
    size: usize, result: Option<usize>) -> bool {
    let old_size = match previous { Some(bytes) => bytes as int, None => 0 };
    let total = used as int - old_size + size as int;
    let admitted = size <= 262_144 && old_size <= used && total <= 1_048_576
        && ((previous is None) ==> rows < 64);
    &&& (result is Some) == admitted
    &&& (result matches Some(bytes) ==> bytes as int == total)
}

pub open spec fn staged_evidence_write_kind(kind: &str, result: bool) -> bool {
    result == (kind@ == "output_change"@)
}

pub open spec fn rollout_policy_bounds(groups: (usize, usize), enabled: bool,
    seed_bytes: usize, basis_points: u16, result: bool) -> bool {
    let members = groups.0 as int + groups.1 as int;
    result == (members <= 64 && basis_points <= 10_000 && seed_bytes <= 128
        && (basis_points > 0 ==> seed_bytes != 0)
        && (enabled ==> members + basis_points as int > 0))
}

pub open spec fn rollout_recovery_policy(recovery: bool, owners: usize,
    seed_bytes: usize, basis_points: u16, result: bool) -> bool {
    result == (recovery ==> (owners, seed_bytes, basis_points) == (0, 0, 0))
}

pub open spec fn rollout_selection_order(enabled: bool, explicit: bool,
    basis_points: u16, result: RolloutChoice) -> bool {
    &&& (result is Selected) == (enabled && explicit)
    &&& (result is Bucket) == (enabled && !explicit && basis_points != 0)
}

pub open spec fn rollout_bucket_member(bucket: u16, basis_points: u16, result: bool) -> bool {
    result == (basis_points as int - bucket as int > 0)
}

pub open spec fn rollout_gate_record_shape(right_gate: bool, format: i64,
    revision: i64, fence: i64, result: bool) -> bool {
    result == (right_gate && format == 1 && revision > 0 && fence >= 0)
}

pub open spec fn rollout_gate_capacity(recovery: bool, result: usize) -> bool {
    (result == 1 && recovery) || (result == 2 && !recovery)
}

pub open spec fn rollout_stored_slot(holder_bytes: usize, digest: bool,
    fence: i64, admission_fence: i64, expiry: i64, result: bool) -> bool {
    result == (digest && 1 <= holder_bytes <= 1200 && 1 <= fence <= admission_fence && expiry >= 1)
}

pub open spec fn rollout_policy_json_size(bytes: usize, result: bool) -> bool {
    result == (bytes <= 49_152)
}

pub open spec fn rollout_policy_selector(id: &str, result: bool) -> bool {
    result == (1 <= id.spec_bytes().len() <= 512 && id@ != "*"@)
}

pub open spec fn publication_receipt_format(format: i64, witness: Option<bool>, result: bool) -> bool {
    result == ((format == 1 && witness is None) || (format == 2 && witness == Some(true)))
}

pub open spec fn publication_receipt_window(revisions: (i64, i64), sequence: (i64, i64, i64),
    maximum: i64, result: bool) -> bool {
    let (before, first, last) = sequence;
    let written = last as int - before as int;
    result == (0 <= revisions.0 <= revisions.1 && before >= 0 && last <= maximum
        && first as int - before as int == 1 && 0 <= written <= 64)
}

pub open spec fn publication_receipt_head(revision: i64, ordinal: i64, predecessor: Option<bool>,
    result: bool) -> bool {
    let shape = (predecessor is Some) == (ordinal > 0) && predecessor != Some(false);
    result == (revision >= 1 && ordinal >= 0 && shape)
}

pub open spec fn publication_receipt_source(current: (&str, &str), updated: (&str, &str),
    head: (&str, &str, i64), last_seq: u64, result: bool) -> bool {
    result == ((current.0@, current.1@) == (updated.0@, updated.1@)
        && (head.0@, head.1@) == (current.0@, current.1@)
        && head.2 as int == last_seq as int)
}

pub open spec fn publication_receipt_field(format: Option<i64>, witness_present: bool, result: bool) -> bool {
    result == (witness_present ==> format != Some(1))
}

pub open spec fn publication_receipt_first(before: i64, result: Option<i64>) -> bool {
    &&& (result is None) == (before == i64::MAX)
    &&& (result matches Some(first) ==> first as int - before as int == 1)
}

pub open spec fn publication_receipt_request(stored: (&str, &str, &str, &str),
    requested: (&str, &str, &str, &str), fingerprint: bool, result: bool) -> bool {
    result == (fingerprint && (stored.0@, stored.1@, stored.2@, stored.3@)
        == (requested.0@, requested.1@, requested.2@, requested.3@))
}

pub open spec fn reconciled_publication_coverage(receipt: &PublicationCoverage, head: &PublicationCoverage,
    incarnation: bool, seal: bool, result: bool) -> bool {
    let newer = receipt.agent_revision <= head.agent_revision && receipt.head_revision <= head.head_revision
        && receipt.last_seq <= head.last_seq && receipt.active_ordinal <= head.active_ordinal;
    result == (incarnation && newer
        && (head.last_seq > receipt.last_seq ==> head.head_revision > receipt.head_revision)
        && (!seal ==> head.active_ordinal > receipt.active_ordinal))
}

pub open spec fn reconciled_publication_predecessor(active: i64, result: Option<i64>) -> bool {
    &&& (result is Some) == (active > 0)
    &&& (result matches Some(prior) ==> prior as int + 1 == active as int)
}

pub open spec fn reconciled_publication_seal(observed: (&str, &str, i64, i64),
    expected: (&str, &str, i64, i64), digest: bool, result: bool) -> bool {
    result == (digest && (observed.0@, observed.1@, observed.2) == (expected.0@, expected.1@, expected.2)
        && expected.3 as int - observed.3 as int >= 0)
}

pub open spec fn reconciled_publication_result(revision: (i64, u64), last: (i64, u64),
    before: i64, count: usize, digest: bool, result: bool) -> bool {
    let rows = last.0 as int - before as int;
    result == (digest && revision.0 as int == revision.1 as int && last.0 as int == last.1 as int
        && rows == count as int && rows <= i64::MAX)
}

pub open spec fn reconciled_publication_row(first: i64, offset: usize, seq: u64, agent: bool,
    result: bool) -> bool {
    result == (agent && offset as int <= i64::MAX && seq as int == first as int + offset as int
        && seq as int <= i64::MAX)
}

pub open spec fn keyed_publication_row(before: i64, first: i64, last: i64, result: bool) -> bool {
    result == (first == last && last as int - before as int == 1)
}

pub open spec fn publication_rollover_disposition(facts: &RolloverFacts, result: RolloverDecision) -> bool {
    let legacy = facts.source is Legacy;
    let closed = facts.permission is Closed;
    let recovery = facts.permission is LegacyRecovery || facts.permission is SegmentedRecovery;
    let early_refusal = legacy && closed;
    let active_rolls = recovery || (legacy && facts.legacy_full)
        || (!facts.batch_empty && !facts.active_fits);
    let invalid_recovery = recovery && (!facts.batch_empty || facts.terminal);
    let physical_limit = active_rolls && (facts.active_empty || (!legacy && facts.terminal));
    let eligible = !early_refusal && facts.whole_fits && !invalid_recovery && !physical_limit;
    &&& (result is Closed) == (early_refusal || (eligible && active_rolls && closed))
    &&& (result is Corrupt) == (!early_refusal && facts.whole_fits && invalid_recovery)
    &&& (result is Capacity) == (!early_refusal && (!facts.whole_fits || (!invalid_recovery && physical_limit)))
    &&& (result is Keep) == (eligible && !active_rolls)
    &&& (result is Seal) == (eligible && active_rolls && !closed)
}

pub open spec fn publication_capacity_bounds(current: (i64, i64), batch: (i64, i64),
    limits: (i64, i64), result: bool) -> bool {
    let count = current.0 as int + batch.0 as int;
    let bytes = current.1 as int + batch.1 as int;
    result == (i64::MIN <= count <= limits.0 && i64::MIN <= bytes <= limits.1)
}

pub open spec fn publication_position_advance(current: &PublicationHeadValues, source: SourceFormat,
    batch: (i64, i64), maximum: i64, result: PublicationPositionDecision) -> bool {
    let revision = if source is Legacy { 1int } else { current.revision as int + 1 };
    let last = current.last_seq as int + batch.0 as int;
    let count = current.active_count as int + batch.0 as int;
    let bytes = current.active_bytes as int + batch.1 as int;
    let lifetime = current.lifetime_bytes as int + batch.1 as int;
    let position_fits = i64::MIN <= last <= maximum;
    let counters_fit = i64::MIN <= count <= i64::MAX
        && i64::MIN <= bytes <= i64::MAX && i64::MIN <= lifetime <= i64::MAX;
    &&& (result is Sequence) == (revision <= i64::MAX && !position_fits)
    &&& (result is Advance) == (revision <= i64::MAX && position_fits && counters_fit)
    &&& (result matches PublicationPositionDecision::Advance(values) ==> (
        values.revision as int, values.last_seq as int, values.active_count as int,
        values.active_bytes as int, values.lifetime_bytes as int
    ) == (revision, last, count, bytes, lifetime))
}

pub open spec fn publication_successor_position(ordinal: i64, last: i64,
    result: Option<(i64, i64)>) -> bool {
    &&& (result is None) == (ordinal == i64::MAX || last == i64::MAX)
    &&& (result matches Some((next, first)) ==> next as int == ordinal as int + 1
        && first as int == last as int + 1)
}

pub open spec fn publication_source_permission(source: SourceFormat, permission: RolloverPermission,
    ordinal: i64, result: bool) -> bool {
    result == (((source is Legacy) ==> ordinal == 0)
        && ((permission is LegacyRecovery) ==> source is Legacy)
        && ((permission is SegmentedRecovery) ==> source is Segmented))
}

pub open spec fn publication_field_authority(key: &str, shadows_canonical: bool, result: bool) -> bool {
    let name = key.spec_bytes();
    let log_namespace = seq![97u8, 103u8, 101u8, 110u8, 116u8, 95u8, 108u8, 111u8, 103u8, 95u8];
    let protected = key@ == "_id"@ || key@ == "document_schema_version"@
        || (0 < name.len() && name[0] == 36u8)
        || (10 <= name.len() && name.subrange(0, 10) == log_namespace);
    result == !(protected || shadows_canonical)
}

pub open spec fn publication_sequence_agreement(planned: u64, supplied: PublicationSequenceField,
    result: Option<i64>) -> bool {
    let consistent = (supplied is Missing) || (supplied matches PublicationSequenceField::Int64(n) && n as int == planned as int);
    &&& (result is Some) == (consistent && planned <= i64::MAX)
    &&& (result matches Some(sequence) ==> sequence as int == planned as int)
}

pub open spec fn retained_projection_binding(format: i64, row: &ProjectionBinding<'_>,
    head: &ProjectionBinding<'_>, embedded: u64, result: bool) -> bool {
    let row_identity = (row.agent_id@, row.incarnation@, row.evidence_generation@);
    let head_identity = (head.agent_id@, head.incarnation@, head.evidence_generation@);
    let stored_position = (row.through as int, row.revision);
    let head_position = (head.through as int, head.revision);
    result == (format == 1 && row_identity == head_identity && stored_position == head_position
        && embedded as int == head.through as int)
}

pub open spec fn retained_evidence_binding(format: i64, row: &ProjectionBinding<'_>,
    head: &ProjectionBinding<'_>, identity_matches: bool, result: bool) -> bool {
    let stored = (row.agent_id@, row.incarnation@, row.evidence_generation@);
    let captured = (head.agent_id@, head.incarnation@, head.evidence_generation@);
    let covered = 1 <= row.through <= head.through && 1 <= row.revision <= head.revision;
    result == (format == 1 && identity_matches && stored == captured && covered)
}

pub open spec fn tool_evidence_position(turn: u64, start: u64, ordinal: u64, output: Option<u64>,
    terminal: Option<u64>, through: u64, maximum: u64, result: bool) -> bool {
    let source = 0 < turn < start <= through <= maximum;
    let created_in_turn = (turn as int + ordinal as int) < start as int;
    let wrote_output = output matches Some(n) ==> start < n <= through;
    let wrote_terminal = terminal matches Some(n) ==> start <= n <= through;
    result == (source && created_in_turn && wrote_output && wrote_terminal)
}

pub open spec fn evidence_message_position(sequence: u64, turn: u64, agent: bool, through: u64,
    result: bool) -> bool {
    let range = 1 <= sequence <= through && 1 <= turn <= through;
    result == (range && (agent ==> turn < sequence))
}

pub open spec fn evidence_queue_position(sequence: u64, consumed: Option<u64>, through: u64,
    result: bool) -> bool {
    let consumer_follows = consumed matches Some(consumer) ==> sequence < consumer <= through;
    result == (1 <= sequence <= through && consumer_follows)
}

pub open spec fn evidence_approval_position(epoch: u64, request: Option<u64>, turn: Option<u64>,
    through: u64, result: bool) -> bool {
    let request_after_epoch = request matches Some(entry) ==> epoch < entry <= through;
    let turn_within_source = turn matches Some(entry) ==> 1 <= entry <= through;
    result == (epoch <= through && request_after_epoch && turn_within_source)
}

pub open spec fn evidence_operation_position(operation: u64, sequence: u64, through: u64,
    result: bool) -> bool {
    let interval = 1 <= operation <= through && 1 <= sequence <= through;
    result == (interval && operation <= sequence)
}

pub open spec fn projection_delta_revision(source: SourceFormat, ordinal: i64, before: i64,
    after: i64, result: bool) -> bool {
    let first = ordinal == 0 && after == 1;
    let successor = after as int == before as int + 1;
    result == if source is Legacy { first } else { successor }
}

pub open spec fn projection_delta_span(before: i64, after: i64, current: u64, next: u64,
    rows: i64, result: bool) -> bool {
    &&& result == (before as int == current as int && after as int == next as int
        && after as int == before as int + rows as int)
}

pub open spec fn projection_delta_evidence_count(rows: usize, result: bool) -> bool {
    result == (rows <= 320)
}

pub open spec fn output_evidence_seek(turn: u64, ordinal: u64, stored_turn: Option<i64>,
    stored_ordinal: Option<i64>, source: u64, through: u64, result: bool) -> bool {
    let turn_key = match stored_turn {
        Some(n) => n as int == turn as int,
        None => turn > i64::MAX,
    };
    let ordinal_key = match stored_ordinal {
        Some(n) => n as int == ordinal as int,
        None => ordinal > i64::MAX,
    };
    result == (source <= through && turn_key && ordinal_key)
}

pub open spec fn output_change_ordinal_bound(ordinal: u64, item: u64, span: u64,
    prior_items: u64, prior_finishes: u64, prior_deltas: u64, next_items: u64, result: bool) -> bool {
    let slots = prior_finishes as int + prior_deltas as int;
    let within_budget = 0 <= ordinal as int - prior_items as int <= slots;
    result == (within_budget && ordinal < span && item < next_items)
}

pub open spec fn output_tool_item_transition(start: bool, finish: bool, empty_output: bool,
    open_text: bool, item: u64, prior_items: u64, result: bool) -> bool {
    let append = start && empty_output && !open_text && item == prior_items;
    let existing = !start && finish && item < prior_items;
    result == (append || existing)
}

pub open spec fn output_tool_counter_transition(start: bool, finish: bool,
    before: (u64, u64, u64), after: (u64, u64, u64), result: bool) -> bool {
    let item_delta = after.0 as int - before.0 as int;
    let start_delta = after.1 as int - before.1 as int;
    let finish_delta = after.2 as int - before.2 as int;
    let expected_start_delta = if start { 1int } else { 0int };
    let expected_finish_delta = if finish { 1int } else { 0int };
    result == (item_delta == start_delta && start_delta == expected_start_delta
        && finish_delta == expected_finish_delta)
}

pub open spec fn output_change_source_window(turn: u64, source: u64, result: Option<(u64, u64)>) -> bool {
    &&& (result is Some) == (0 < turn < source)
    &&& (result matches Some((previous, span)) ==> previous as int + 1 == source as int
        && turn as int + span as int == source as int)
}

pub open spec fn evidence_seek_field_shape(output_change: bool, turn: EvidenceSeekField,
    ordinal: EvidenceSeekField, result: bool) -> bool {
    let numeric = turn is Int64 && ordinal is Int64;
    let absent = turn is Missing && ordinal is Missing;
    result == ((numeric && output_change) || (absent && !output_change))
}

pub open spec fn projection_lag_identity(observed: (&str, &str), captured: (&str, &str), result: bool) -> bool {
    result == ((observed.0@, observed.1@) == (captured.0@, captured.1@))
}

pub open spec fn output_original_row_admission(kind: &str, stored: bool, latest_turn: Option<u64>,
    captured: u64, result: bool) -> bool {
    let future_turn = latest_turn matches Some(turn) && turn > captured;
    let immutable = kind@ == "output_change"@;
    let already_present = kind@ == "turn_output"@ && future_turn;
    result == !(stored && (immutable || already_present))
}

pub open spec fn output_planner_limits(writes: usize, cached: usize, result: bool) -> bool {
    result == (writes <= 192 && cached <= 193)
}

pub open spec fn queued_source_evidence(requested: u64, row: Option<(u64, Option<u64>)>,
    result: bool) -> bool {
    result == (row == Some((requested, None)))
}

pub open spec fn retained_turn_write_authority(observed: TurnEvidenceObservation, sequence: u64,
    captured: u64, result: bool) -> bool {
    let can_initialize = captured < sequence && observed is Missing;
    result == (observed is Exact || can_initialize)
}

pub open spec fn preparation_append_binding(current_revision: u64, revision: u64, current: u64,
    next: u64, rows: u64, result: bool) -> bool {
    let added = next as int - current as int;
    result == (current_revision <= revision && added == rows as int)
}

pub open spec fn preparation_recovery_shape(empty: bool, same_conversation: bool,
    same_worktree: bool, ready: bool, result: bool) -> bool {
    let changed = !empty || !same_conversation || !same_worktree || ready;
    result == !changed
}

pub open spec fn preparation_lineage_binding(current: &PublicationLineage<'_>,
    next: &PublicationLineage<'_>, result: bool) -> bool {
    let original = (current.fingerprint@, current.creation_worktree@, current.owner@,
        current.sandbox@, current.workspace@);
    let proposed = (next.fingerprint@, next.creation_worktree@, next.owner@,
        next.sandbox@, next.workspace@);
    result == (original == proposed)
}

pub open spec fn preparation_generation_binding(projected: (u64, u64), captured: (u64, u64),
    result: bool) -> bool {
    result == (projected == captured)
}

pub open spec fn admission_bson_position(revision: u64, sequence: u64, result: Option<(i64, i64)>) -> bool {
    &&& (result is Some) == (revision <= i64::MAX && sequence <= i64::MAX)
    &&& (result matches Some((stored_revision, stored_sequence))
        ==> stored_revision as int == revision as int && stored_sequence as int == sequence as int)
}

pub open spec fn publication_batch_binding(batch: (&str, &str, i64), head: (&str, &str, i64),
    result: bool) -> bool {
    result == ((batch.0@, batch.1@, batch.2) == (head.0@, head.1@, head.2))
}

pub open spec fn publication_seal_input(operation_bytes: usize, generic: bool, leaf_bytes: Option<i64>,
    count: i64, result: bool) -> bool {
    let span = count as int * 32;
    let exact = match leaf_bytes {
        Some(bytes) => bytes as int == span,
        None => span < i64::MIN || i64::MAX < span,
    };
    result == (generic && 1 <= operation_bytes <= 512 && exact)
}

pub open spec fn publication_seal_size(bytes: usize, cap: usize, result: bool) -> bool {
    result == (0 <= cap as int - bytes as int)
}

pub open spec fn publication_append_count(rows: usize, limit: usize, result: bool) -> bool {
    result == (0 <= limit as int - rows as int)
}

pub open spec fn projection_head_identity(before: (&str, &str, &str), after: (&str, &str, &str),
    result: bool) -> bool {
    let source = (before.0@, before.1@, before.2@);
    let successor = (after.0@, after.1@, after.2@);
    result == (source == successor)
}

pub open spec fn staged_generation_fence(fence: i64, result: Option<u64>) -> bool {
    &&& (result is Some) == (0 < fence)
    &&& (result matches Some(generation) ==> generation as int == fence as int)
}

pub open spec fn staged_source_renewal(sequence: u64, result: bool) -> bool {
    let completed = sequence as int / 64;
    result == (completed * 64 == sequence as int)
}

pub open spec fn reconciled_publication_span(before: i64, last: i64, result: Option<(u16, u16)>) -> bool {
    let span = last as int - before as int;
    &&& (result is Some) == (0 <= span <= u16::MAX)
    &&& (result matches Some((count, limit)) ==> count as int == span
        && limit >= 1 && limit >= count && (limit == 1 || limit == count))
}

pub open spec fn current_publication_witness_selection(first: Option<i64>, next: i64,
    result: CurrentPublicationWitness) -> bool {
    let older = first matches Some(revision) && next < revision;
    &&& (result is Select) == (first is None)
    &&& (result is KeepFirst) == older
    &&& (result is Refuse) == (first is Some && !older)
}

pub open spec fn active_proof_wire_fields(owner: bool, format: i64, revision: i64, generic: bool,
    bytes: Option<i64>, rows: i64, result: bool) -> bool {
    let leaf_span = rows as int * 32;
    let exact = match bytes {
        Some(length) => length as int == leaf_span,
        None => leaf_span < i64::MIN || i64::MAX < leaf_span,
    };
    result == (owner && generic && (format, revision > 0) == (1, true) && exact)
}

pub open spec fn segmented_append_position(head: i64, offset: u64, maximum: i64,
    result: Option<i64>) -> bool {
    let next = head as int + offset as int + 1;
    &&& (result is Some) == (offset < i64::MAX && i64::MIN <= next <= maximum)
    &&& (result matches Some(position) ==> position as int == next)
}

pub open spec fn normal_rollover_hint(empty: bool, whole_fits: bool, active_fits: bool,
    result: NormalRolloverDecision) -> bool {
    &&& (result is Capacity) == !whole_fits
    &&& (result is Rollover) == (whole_fits && !empty && !active_fits)
    &&& (result is Keep) == (whole_fits && (empty || active_fits))
}

pub open spec fn captured_point_request(sequences: Seq<u64>, head: u64, result: bool) -> bool {
    let count = sequences.len();
    let within_head = forall |i: int| 0 <= i < count ==> 1 <= #[trigger] sequences[i] <= head;
    let ordered = forall |i: int| 0 < i < count ==> sequences[i - 1] < #[trigger] sequences[i];
    result == (1 <= count <= 32 && within_head && ordered)
}

pub open spec fn rollout_gate_fence_carry(observed: Option<i64>, result: i64) -> bool {
    observed == Some(result) || (observed is None && result == 0)
}

pub open spec fn preparation_slot_gate_kind(grant: PreparationGrant, result: PreparationSlotGate) -> bool {
    &&& (result is Segments) == (grant is Activation)
    &&& (result is Recovery) == (grant is Recovery)
    &&& (result is None) == (grant is None || grant is Rollover)
}

pub open spec fn preparation_permit_binding(gate: bool, holder: (&str, &str), fingerprint: bool,
    result: bool) -> bool {
    let foreign = holder.0@ != holder.1@ || !gate || !fingerprint;
    result == !foreign
}

pub open spec fn preparation_admission_matrix(source: SourceFormat, grant: PreparationGrant,
    bootstrap: bool, result: PreparationAdmission) -> bool {
    let legacy = source is Legacy;
    let conflict = (legacy && grant is Rollover) || (!legacy && (bootstrap || grant is Activation));
    &&& (result is Conflict) == conflict
    &&& (result is Closed) == (legacy && grant is None)
    &&& (result matches PreparationAdmission::Permitted(permission) && permission is Normal)
        == ((legacy && grant is Activation) || (!legacy && !bootstrap && grant is Rollover))
    &&& (result matches PreparationAdmission::Permitted(permission) && permission is Closed)
        == (!legacy && !bootstrap && grant is None)
    &&& (result matches PreparationAdmission::Permitted(permission) && permission is LegacyRecovery)
        == (legacy && grant is Recovery)
    &&& (result matches PreparationAdmission::Permitted(permission) && permission is SegmentedRecovery)
        == (!legacy && !bootstrap && grant is Recovery)
}

}
