use cma_usage::{measured_prepare_rules::MeasuredPrepareResource, measured_publication_rules::*};
use vstd::prelude::*;
verus! {
fn current_head() -> (head: MeasuredPublicationHead<'static>)
    ensures head.evidence_id == "evidence", head.input_digest == "result",
{
    MeasuredPublicationHead {
        fact_id: "fact", revision: 3, event_id: "event", digest: "digest",
        evidence_id: "evidence", input_digest: "result",
        resource: MeasuredPrepareResource {
            runtime_id: Some("pod"), runtime_generation: Some(4),
            home_id: Some("home"), home_generation: Some("generation"),
        },
    }
}

pub fn equal_result_digest_does_not_authorize_different_evidence() {
    proof { reveal_strlit("evidence"); reveal_strlit("other"); }
    let head = current_head();
    let other = MeasuredPublicationHead { evidence_id: "other", ..head };
    let same = measured_publication_same_head(Some(head), Some(head));
    let conflict = measured_publication_same_head(Some(head), Some(other));
    let missing = measured_publication_same_head(Some(head), None);
    assert(same && !conflict && !missing); // checks measured_publication_same_head_rule as measured_publication_same_head with measured_publication_rules::equal_result_digest_does_not_authorize_different_evidence in measured_publication_boundary::equal_result_digest_does_not_reconcile_different_head
}

pub fn repair_retains_the_manifest_even_when_the_fact_is_unchanged() {
    let head = Some(current_head());
    let ordinary = measured_publication_plan(head, head, Some("result"), None, true);
    let repair = measured_publication_plan(head, head, Some("result"), None, false);
    let held = measured_publication_plan(head, head, Some("result"), Some("gap"), true);
    let first = measured_publication_plan(None, None, None, None, true);
    let ghost normal_skips_retain = ordinary matches Some(plan) && plan.write is Unchanged && !plan.retain_manifest;
    let ghost repair_retains = repair matches Some(plan) && plan.write is Unchanged && plan.retain_manifest;
    let ghost hold_stages = held matches Some(plan) && plan.write is Hold && plan.retain_manifest && plan.stage_hold;
    let ghost fresh_writes = first matches Some(plan) && plan.write is Fact && plan.retain_manifest;
    assert(normal_skips_retain && repair_retains && hold_stages && fresh_writes); // checks measured_publication_plan_rule as measured_publication_plan with measured_publication_rules::repair_retains_the_manifest_even_when_the_fact_is_unchanged in measured_publication_boundary::held_and_retained_repair_keep_the_original_publication_order
}

pub fn same_lease_requires_same_replay_turn_and_predecessor() {
    let original = MeasuredPublicationStream {
        id: "stream", source: "source", epoch: "epoch", namespace: "namespace",
        owner: "owner", issuer: "issuer", sandbox: "sandbox", capture: 100, tracking: 30,
        next: 360, replay: 300, replay_turn: true, sequence: 4, previous: Some("result"),
    };
    let other_turn = MeasuredPublicationStream { replay_turn: false, ..original };
    let missing_previous = MeasuredPublicationStream { previous: None, ..original };
    let same = measured_publication_same_stream(&original, &original);
    let wrong_turn = measured_publication_same_stream(&original, &other_turn);
    let wrong_previous = measured_publication_same_stream(&original, &missing_previous);
    assert(same && !wrong_turn && !wrong_previous); // checks measured_publication_same_stream_rule as measured_publication_same_stream with measured_publication_rules::same_lease_requires_same_replay_turn_and_predecessor in measured_publication_boundary::lease_fences_the_exact_stream_record
}

pub fn replay_wrap_uses_the_original_retention_floor() {
    let current = MeasuredPublicationPositions { next: 480, replay: 420, replay_turn: true };
    let replay = measured_publication_positions(current, 420, 120, 2_592_180, true, true);
    let stopped = measured_publication_positions(current, 420, 120, 2_592_180, true, false);
    let forward = measured_publication_positions(current, 480, 120, 2_592_180, false, true);
    assert(replay.next == 480 && replay.replay == 180 && !replay.replay_turn && stopped == current && forward.next == 540 && forward.replay == 420 && forward.replay_turn); // checks measured_publication_positions_rule as measured_publication_positions with measured_publication_rules::replay_wrap_uses_the_original_retention_floor in measured_publication_boundary::publication_preserves_forward_replay_and_repair_cursors
}

pub fn held_windows_never_stage_completeness() {
    let bypass = measured_publication_completeness(MeasuredPublicationWrite::Hold, true);
    let stage = measured_publication_completeness(MeasuredPublicationWrite::Fact, true);
    let consult = measured_publication_completeness(MeasuredPublicationWrite::Unchanged, false);
    assert(bypass is Skip && stage is Stage && consult is ReadRetained); // checks measured_publication_completeness_rule as measured_publication_completeness with measured_publication_rules::held_windows_never_stage_completeness in measured_publication_boundary::completeness_reads_existing_chain_only_when_switch_is_off
}

pub fn retained_manifest_checks_bytes_under_the_same_identifiers() {
    let encoded = [1u8, 2u8];
    let changed = [1u8, 3u8];
    let expected = MeasuredManifestRecord { id: "id", stream: "stream", owner: "owner", sandbox: "sandbox", digest: "digest", bytes: &encoded };
    let stored = MeasuredStoredManifest { fields: 9, id: Some("id"), version: Some(1), stream: Some("stream"), owner: Some("owner"), sandbox: Some("sandbox"), source: Some("digest"), part: Some(0), digest: Some("digest"), bytes: Some(&encoded) };
    let replaced = MeasuredStoredManifest { bytes: Some(&changed), ..stored };
    let duplicate = measured_publication_retention(Some(&stored), &expected);
    let conflict = measured_publication_retention(Some(&replaced), &expected);
    let missing = measured_publication_retention(None, &expected);
    assert(duplicate is Retain && conflict is Refuse && missing is Insert); // checks measured_publication_retention_rule as measured_publication_retention with measured_publication_rules::retained_manifest_checks_bytes_under_the_same_identifiers in measured_publication_boundary::manifest_retention_requires_every_coordinate_and_byte
}

pub fn event_id_failure_precedes_the_unrepresentable_successor() {
    let accepted = measured_publication_append(0, Some(""));
    let limit = measured_publication_append(i64::MAX as u64 - 1, Some("event"));
    let absent = measured_publication_append(i64::MAX as u64, None);
    let overflow = measured_publication_append(i64::MAX as u64, Some("event"));
    assert(accepted == Ok(("", 1)) && limit == Ok(("event", i64::MAX)) && absent == Err(MeasuredAppendError::EventId) && overflow == Err(MeasuredAppendError::Sequence)); // checks measured_publication_append_rule as measured_publication_append with measured_publication_rules::event_id_failure_precedes_the_unrepresentable_successor in measured_publication_boundary::append_keeps_event_id_and_signed_sequence_error_order
}

pub fn opening_precedes_only_the_first_fact() {
    let first = measured_publication_opening(MeasuredPublicationWrite::Fact, 0);
    let held = measured_publication_opening(MeasuredPublicationWrite::Hold, 0);
    let later = measured_publication_opening(MeasuredPublicationWrite::Fact, 1);
    assert(first && !held && !later); // checks measured_publication_opening_rule as measured_publication_opening with measured_publication_rules::opening_precedes_only_the_first_fact in measured_publication_boundary::only_the_first_fact_opens_the_stream
}

}
