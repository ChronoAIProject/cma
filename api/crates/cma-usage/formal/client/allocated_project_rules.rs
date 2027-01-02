use cma_usage::allocated_payload_rules::PayloadResourceFields;
use cma_usage::allocated_project_rules::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn capture_requires_the_stored_revision() {
    let source = CaptureIdentity {
        transaction: "tx", sandbox: "box", owner: "owner", stream: "stream", revision: 5,
    };
    let valid = StoredCaptureIdentity {
        transaction: Some("tx"), sandbox: Some("box"), owner: Some("owner"),
        stream: Some("stream"), revision: Some(5),
    };
    let missing = StoredCaptureIdentity { revision: None, ..valid };
    let accepted = capture_identity(&valid, &source);
    let rejected = capture_identity(&missing, &source);
    assert(accepted && !rejected); // checks capture_identity_rule as capture_identity with allocated_project_rules::capture_requires_the_stored_revision in allocated_project::checks_capture_admission
}

pub fn completion_tags_are_distinct() {
    let pending = capture_is_pending(Some(false));
    let complete = capture_is_pending(Some(true));
    let invalid = capture_is_pending(None);
    assert(pending == Some(true) && complete == Some(false) && invalid.is_none()); // checks capture_is_pending_rule as capture_is_pending with allocated_project_rules::completion_tags_are_distinct in allocated_project::checks_capture_admission
}

pub fn capture_gap_precedes_binding_and_revision_wait() {
    let stream = ProjectionCoordinates { owner: "owner", sandbox: "box", first: 2, last: 5, projected: Some(3) };
    let gap = ProjectionSource {
        owner: "owner", sandbox: "box", revision: 5, previous: Some(4),
        started: 20, ended: 21, source_gap: true, running: true, disk_gib: 1,
        bindings: PayloadResourceFields {
            runtime_id: Some("runtime"), runtime_generation: None, home_id: None, home_generation: None,
        },
    };
    let gap_result = projection_admission(&stream, &gap);
    let missing = ProjectionSource { source_gap: false, ..gap };
    let missing_result = projection_admission(&stream, &missing);
    let empty = ProjectionSource { ended: 20, ..missing };
    let waiting = projection_admission(&stream, &empty);
    let next = ProjectionSource { previous: Some(3), ..empty };
    let admitted = projection_admission(&stream, &next);
    let outside = ProjectionSource { revision: 6, ..next };
    let rejected = projection_admission(&stream, &outside);
    assert((gap_result matches ProjectionAdmission::Hold(reason) && reason@ == "source_gap"@) && (missing_result matches ProjectionAdmission::Hold(reason) && reason@ == "binding_missing"@) && waiting is Wait && admitted is Project && rejected is Corrupt); // checks projection_admission_rule as projection_admission with allocated_project_rules::capture_gap_precedes_binding_and_revision_wait in allocated_project::checks_capture_admission
}

pub fn cursor_requires_a_nonnegative_bson_integer() {
    let negative = projection_cursor(Some(-1));
    let zero = projection_cursor(Some(0));
    let missing = projection_cursor(None);
    assert(negative.is_none() && zero == Some(0) && missing.is_none()); // checks projection_cursor_rule as projection_cursor with allocated_project_rules::cursor_requires_a_nonnegative_bson_integer in allocated_project::checks_write_plan
}

pub fn window_part_advances_at_the_page_boundary() {
    let first = projection_part(61, 3899, 64);
    let second = projection_part(61, 3900, 64);
    let before = projection_part(61, 59, 64);
    assert(first == Some(0) && second == Some(1) && before.is_none()); // checks projection_part_rule as projection_part with allocated_project_rules::window_part_advances_at_the_page_boundary in allocated_project::checks_write_plan
}

pub fn writes_evidence_before_outbox_and_fences_last() {
    let first = projection_writes(0, 61, 120, false, 5, Some(4));
    let done = projection_writes(2, 120, 126, true, 5, Some(4));
    assert(first.opening_part == Some(-1i64) && first.expected_cursor == 61 && first.next_cursor == 120 && !first.complete && first.projected_revision == Some(4) && first.steps@ == seq![ProjectionWrite::Evidence, ProjectionWrite::UsageOutbox, ProjectionWrite::CaptureCursor, ProjectionWrite::Stream, ProjectionWrite::CompletenessFence] && done.opening_part.is_none() && done.expected_cursor == 120 && done.next_cursor == 126 && done.complete && done.projected_revision == Some(5)); // checks projection_writes_rule as projection_writes with allocated_project_rules::writes_evidence_before_outbox_and_fences_last in allocated_project::checks_write_plan
}

pub fn requires_one_match_for_each_write() {
    let zero = projection_matched(0);
    let one = projection_matched(1);
    let two = projection_matched(2);
    assert(!zero && one && !two); // checks projection_matched_rule as projection_matched with allocated_project_rules::requires_one_match_for_each_write in allocated_project::checks_write_plan
}

pub fn keeps_the_outbox_byte_limit() {
    let limit = projection_payload_size(524288);
    let excess = projection_payload_size(524289);
    assert(limit && !excess); // checks projection_payload_size_rule as projection_payload_size with allocated_project_rules::keeps_the_outbox_byte_limit in allocated_project::checks_write_plan
}

pub fn retries_only_the_two_original_body_errors() {
    let transient = projection_body_retry(true, false);
    let duplicate = projection_body_retry(false, true);
    let other = projection_body_retry(false, false);
    assert(transient && duplicate && !other); // checks projection_body_retry_rule as projection_body_retry with allocated_project_rules::retries_only_the_two_original_body_errors in allocated_project::checks_write_plan
}

pub fn pairs_only_available_evidence_and_ids() {
    let empty = projection_evidence_count(0, 2);
    let shorter_ids = projection_evidence_count(3, 1);
    let shorter_facts = projection_evidence_count(2, 4);
    assert(empty.is_none() && shorter_ids == Some(1) && shorter_facts == Some(2)); // checks projection_evidence_count_rule as projection_evidence_count with allocated_project_rules::pairs_only_available_evidence_and_ids in allocated_project::checks_write_plan
}

pub fn only_commit_releases_the_projected_result() {
    let unchanged = projection_finish::<u8>(ProjectCommit::Committed, false);
    let changed = projection_finish::<u8>(ProjectCommit::Committed, true);
    let retry = projection_finish::<u8>(ProjectCommit::Retry, true);
    let error = projection_finish(ProjectCommit::Failed(9u8), true);
    assert(unchanged == Some(Ok(false)) && changed == Some(Ok(true)) && retry.is_none() && error == Some(Err(9u8))); // checks projection_finish_rule as projection_finish with allocated_project_rules::only_commit_releases_the_projected_result in allocated_project::checks_write_plan
}

pub fn retry_delays_use_the_original_schedule() {
    let first = projection_delay(0);
    let first_retry = projection_delay(1);
    let second_retry = projection_delay(2);
    let third_retry = projection_delay(3);
    let last_retry = projection_delay(4);
    let exhausted = projection_delay(5);
    assert(first.is_none() && first_retry == Some(25) && second_retry == Some(50) && third_retry == Some(100) && last_retry == Some(200) && exhausted.is_none()); // checks projection_delay_rule as projection_delay with allocated_project_rules::retry_delays_use_the_original_schedule in allocated_project::checks_write_plan
}

}
