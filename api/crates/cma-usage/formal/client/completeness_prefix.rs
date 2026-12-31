use cma_usage::completeness_prefix::ClosedMinute::{CheckRetirement, Full};
use cma_usage::completeness_prefix::ProjectedFrontier::ReadCapture;
use cma_usage::completeness_prefix::{
    closed_minute, closes_retirement, completed_capture_end, multipart_predecessor,
    projected_frontier, CaptureLink, CompletedCapture, RetirementEvidence,
};
use vstd::prelude::*;

verus! {

pub fn check_projected_frontier() {
    let front = projected_frontier(Some(7), 9, 6);
    assert(front matches ReadCapture(rev) && rev == 7);
    let impossible = projected_frontier(Some(10), 9, 6);
    assert(impossible is Invalid); // checks projected_frontier_rule as completeness_projected_frontier with check_projected_frontier in completeness_prefix::tests::closed_allocated_minutes_need_only_their_verified_prefix
    let none = projected_frontier(None, 9, 6);
    assert(none is Wait);
}

pub fn check_completed_capture() {
    let actual = CompletedCapture {
        link: CaptureLink { stream: "s", owner: "payer", sandbox: "box", revision: 7 },
        start: 60, end: 120, next_second: Some(120), complete: true, held: false, gap: false,
    };
    let end = completed_capture_end(actual,
        CaptureLink { stream: "s", owner: "payer", sandbox: "box", revision: 7 }, (0, 180));
    assert(end == Some(120)); // checks completed_capture_rule as completeness_completed_capture with check_completed_capture in completeness_prefix::tests::projected_prefix_custody
    let wrong_owner = CompletedCapture {
        link: CaptureLink { stream: "s", owner: "other", sandbox: "box", revision: 7 },
        start: 60, end: 120, next_second: Some(120), complete: true, held: false, gap: false,
    };
    let none = completed_capture_end(wrong_owner,
        CaptureLink { stream: "s", owner: "payer", sandbox: "box", revision: 7 }, (0, 180));
    assert(none is None);
}

pub fn check_multipart_predecessor() {
    let linked = multipart_predecessor(9, 8, 7, Some("digest"), "digest");
    assert(linked); // checks multipart_predecessor_rule as completeness_multipart_predecessor with check_multipart_predecessor in completeness_prefix::tests::projected_prefix_custody
    let wrong_digest = multipart_predecessor(9, 8, 7, Some("other"), "digest");
    assert(!wrong_digest);
    let wrong_position = multipart_predecessor(9, 10, 9, Some("digest"), "digest");
    assert(!wrong_position);
}

pub fn check_closed_minute() {
    let closed = closed_minute(86_340, 80_000, 86_400, false);
    assert(closed matches Full { end } && end == 86_400);
    let open = closed_minute(86_340, 80_000, 86_399, false);
    assert(open is Wait); // checks closed_minute_rule as completeness_closed_minute with check_closed_minute in completeness_prefix::tests::closed_allocated_minutes_need_only_their_verified_prefix
    let retirement = closed_minute(86_340, 80_000, 86_399, true);
    assert(retirement matches CheckRetirement { end, next_minute } && end == 86_399 && next_minute == 86_400);
}

pub fn check_retirement() {
    let retired = closes_retirement(RetirementEvidence {
        complete: Some(true), projection_hold: false, source_gap: false, ended_at: 86_430,
        status: "retired", terminated: true, running: false, disk_gib: 0,
    }, 86_430);
    assert(retired);
    let gap = closes_retirement(RetirementEvidence {
        complete: Some(true), projection_hold: false, source_gap: true, ended_at: 86_430,
        status: "retired", terminated: true, running: false, disk_gib: 0,
    }, 86_430);
    assert(!gap); // checks closes_retirement_rule as completeness_closes_retirement with check_retirement in completeness_prefix::tests::closed_allocated_minutes_need_only_their_verified_prefix
}

}
