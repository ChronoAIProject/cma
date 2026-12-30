use cma_usage::{
    capture_index_matches, outbox_fields, projection_decision, projection_step, stream_contains_capture,
    usage_export::EvidenceError, CaptureIdentity, CaptureIndex, EventScope, ProjectionSource,
    ProjectionStep, SourceScope, StreamScope,
};
use vstd::prelude::*;

verus! {

fn check_capture_index() {
    let index = CaptureIndex {
        id: Some("capture"), sandbox: Some("sandbox"), owner: Some("owner"),
        stream: Some("stream"), revision: Some(i64::MAX),
    };
    let key = CaptureIdentity {
        id: "capture", sandbox: "sandbox", owner: "owner", stream: "stream",
        revision: i64::MAX as u64,
    };
    let ok = capture_index_matches(index, key);
    assert(ok); // checks capture_index_rule as export_capture_index with check_capture_index in usage_compatibility::allocated_projection::allocated_capture_requires_exact_retained_index
    let refused = capture_index_matches(CaptureIndex { revision: None, ..index }, key);
    assert(!refused);
}

fn check_projection_scope(revision: u64) {
    let scope = StreamScope {
        owner: "owner", sandbox: "sandbox", first_revision: 8, last_revision: 11,
    };
    let matched = stream_contains_capture(scope, "owner", "sandbox", revision);
    assert(matched <==> 8 <= revision <= 11); // checks projection_scope_rule as export_projection_scope with check_projection_scope in usage_compatibility::allocated_projection::allocated_projection_keeps_custody_and_hold_order
    let exact = stream_contains_capture(scope, "owner", "sandbox", 11);
    assert(exact);
    let foreign = stream_contains_capture(scope, "owner", "sandbox", 7);
    assert(!foreign);
}

fn check_projection_step() {
    let source = ProjectionSource {
        gap: true, started_at: 59, ended_at: 121, running: true, disk_gib: 8,
        runtime_id: false, runtime_generation: true, home_id: true, home_generation: false,
        previous_revision: Some(8),
    };
    let gap = projection_step(source, Some(7));
    assert(gap matches ProjectionStep::Hold(reason) && reason@ == "source_gap"@); // checks projection_step_rule as export_projection_step with check_projection_step in usage_compatibility::allocated_projection::allocated_projection_keeps_custody_and_hold_order
    let with_row = ProjectionSource { gap: false, ..source };
    let missing = projection_step(with_row, Some(7));
    assert(missing matches ProjectionStep::Hold(reason) && reason@ == "binding_missing"@);
    let zero = ProjectionSource { ended_at: 59, ..with_row };
    let wait = projection_step(zero, Some(7));
    assert(wait is Wait);
    let done = projection_step(zero, Some(8));
    assert(done is Project);
}

fn check_projection_decision() {
    let stream = StreamScope {
        owner: "owner", sandbox: "sandbox", first_revision: 8, last_revision: 11,
    };
    let capture = SourceScope { owner: "owner", sandbox: "sandbox", revision: 11 };
    let source = ProjectionSource {
        gap: true, started_at: 59, ended_at: 121, running: true, disk_gib: 8,
        runtime_id: false, runtime_generation: true, home_id: true, home_generation: false,
        previous_revision: Some(8),
    };
    let valid = projection_decision(stream, capture, source, None);
    assert(valid matches Ok(ProjectionStep::Hold(reason)) && reason@ == "source_gap"@); // checks projection_decision_rule as export_projection_decision with check_projection_decision in usage_compatibility::allocated_projection::allocated_projection_keeps_custody_and_hold_order
    let outside = projection_decision(stream, SourceScope { revision: 12, ..capture }, source, None);
    assert(outside == Err(EvidenceError::Corrupt));
}

fn check_projection_outbox() {
    let scope = EventScope { stream: "stream", owner: "owner", sandbox: "sandbox", source: "capture" };
    let valid = outbox_fields(scope, -1, 1, 524_288, Some("event"));
    assert(valid matches Ok(fields) && fields.format == 1 && fields.sequence == 2 && fields.part == -1
        && fields.event_id@ == "event"@ && fields.charge_disposition@ == "nonbillable_shadow"@
        && fields.scope.stream@ == "stream"@ && fields.scope.owner@ == "owner"@
        && fields.scope.sandbox@ == "sandbox"@ && fields.scope.source@ == "capture"@); // checks projection_outbox_rule as export_projection_outbox with check_projection_outbox in usage_compatibility::allocated_projection::allocated_append_preserves_canonical_outbox_bytes
    let large = outbox_fields(scope, -1, 1, 524_289, Some("event"));
    let overflow = outbox_fields(scope, -1, i64::MAX as u64, 20, Some("event"));
    let malformed = outbox_fields(scope, -1, 1, 20, None);
    assert(large == Err(EvidenceError::Corrupt) && overflow == Err(EvidenceError::Corrupt)
        && malformed == Err(EvidenceError::Corrupt));
}

}
