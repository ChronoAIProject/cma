//! Close allocated minutes only against retained projected evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_prefix_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectedFrontier {
    Wait,
    Invalid,
    AtHead(u64),
    ReadCapture(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projected_frontier_rule(projected, captured, sequence, result)))]
pub fn projected_frontier(
    projected: Option<u64>,
    captured: u64,
    sequence: u64,
) -> ProjectedFrontier {
    let Some(projected) = projected else {
        return ProjectedFrontier::Wait;
    };
    if projected == 0 || projected > captured {
        return ProjectedFrontier::Invalid;
    }
    if sequence == 0 {
        return ProjectedFrontier::Wait;
    }
    if projected == captured {
        ProjectedFrontier::AtHead(projected)
    } else {
        ProjectedFrontier::ReadCapture(projected)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CaptureLink<'a> {
    pub stream: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CompletedCapture<'a> {
    pub link: CaptureLink<'a>,
    pub start: u64,
    pub end: u64,
    pub next_second: Option<u64>,
    pub complete: bool,
    pub held: bool,
    pub gap: bool,
}

/// Bind a retained capture to the projected revision and its original owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_capture_rule(capture, expected, bounds, result)))]
pub fn completed_capture_end(
    capture: CompletedCapture<'_>,
    expected: CaptureLink<'_>,
    bounds: (u64, u64),
) -> Option<u64> {
    if !capture.complete || capture.held || capture.gap || capture.next_second != Some(capture.end)
    {
        return None;
    }
    if capture.link.stream != expected.stream
        || capture.link.owner != expected.owner
        || capture.link.sandbox != expected.sandbox
        || capture.link.revision != expected.revision
        || !(bounds.0 <= capture.start && capture.start <= capture.end && capture.end <= bounds.1)
    {
        return None;
    }
    Some(capture.end)
}

/// The first pending part must immediately follow an event of the projected prefix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures multipart_predecessor_rule(current, first, previous, declared_digest, actual_digest, result)))]
pub fn multipart_predecessor(
    current: u64,
    first: u64,
    previous: u64,
    declared_digest: Option<&str>,
    actual_digest: &str,
) -> bool {
    first <= current
        && previous >= 2
        && first.checked_sub(1) == Some(previous)
        && match declared_digest {
            Some(digest) => digest == actual_digest,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClosedMinute {
    Invalid,
    Wait,
    Full { end: u64 },
    CheckRetirement { end: u64, next_minute: u64 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closed_minute_rule(minute, capture_start, projected_through, caught_up, result)))]
pub fn closed_minute(
    minute: u64,
    capture_start: u64,
    projected_through: u64,
    caught_up: bool,
) -> ClosedMinute {
    if minute % 60 != 0 || minute < capture_start - capture_start % 60 {
        return ClosedMinute::Invalid;
    }
    let Some(end) = minute.checked_add(60) else {
        return ClosedMinute::Invalid;
    };
    if projected_through >= end {
        ClosedMinute::Full { end }
    } else if caught_up && minute < projected_through {
        ClosedMinute::CheckRetirement {
            end: projected_through,
            next_minute: end,
        }
    } else {
        ClosedMinute::Wait
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementEvidence<'a> {
    pub complete: Option<bool>,
    pub projection_hold: bool,
    pub source_gap: bool,
    pub ended_at: u64,
    pub status: &'a str,
    pub terminated: bool,
    pub running: bool,
    pub disk_gib: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures closes_retirement_rule(evidence, through, result)))]
pub fn closes_retirement(evidence: RetirementEvidence<'_>, through: u64) -> bool {
    evidence.complete == Some(true)
        && !evidence.projection_hold
        && !evidence.source_gap
        && evidence.ended_at == through
        && evidence.status == "retired"
        && evidence.terminated
        && !evidence.running
        && evidence.disk_gib == 0
}

#[cfg(test)]
mod tests;
