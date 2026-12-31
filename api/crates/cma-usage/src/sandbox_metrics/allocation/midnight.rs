use crate::sandbox_usage::UsageEventKind;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("midnight_spec.rs");

/// The revision and the original, unclipped interval observed in the ledger.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RevisionEdge {
    pub revision: u64,
    pub start: u64,
    pub end: u64,
}

/// Decide whether two observed edges join at the same internal cut.
#[cfg_attr(verus_keep_ghost, verus_spec(joins => ensures midnight_join_rule(previous, next, cut, joins)))]
pub fn joins_at(previous: RevisionEdge, next: RevisionEdge, cut: u64) -> bool {
    if previous.revision == next.revision {
        previous.start == next.start
            && previous.end == next.end
            && previous.start < cut
            && cut < previous.end
    } else {
        previous.revision.checked_add(1) == Some(next.revision)
    }
}

/// Admit a zero-length event exactly at the start for the internal-cut evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures start_event_rule(from, to, created_at, start, end, selected)))]
pub fn start_event(from: u64, to: u64, created_at: u64, start: u64, end: u64) -> bool {
    created_at < from && from < to && start == from && end == from
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RevisionSpan {
    pub first: Option<RevisionEdge>,
    pub last: Option<RevisionEdge>,
    pub broken: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl RevisionSpan {
    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        appended_span(*old(self), next, cut, *final(self)),
    ))]
    pub fn append(&mut self, next: Self, cut: Option<u64>) {
        self.broken = self.broken || next.broken;
        if let Some(first) = next.first {
            if let Some(last) = self.last {
                let follows = match cut {
                    Some(cut) => joins_at(last, first, cut),
                    None => last.revision.checked_add(1) == Some(first.revision),
                };
                self.broken = self.broken || !follows;
            } else {
                self.first = Some(first);
            }
            self.last = next.last;
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        pushed_edge(*old(self), edge, *final(self)),
    ))]
    pub fn push(&mut self, edge: RevisionEdge) {
        self.append(
            Self {
                first: Some(edge),
                last: Some(edge),
                broken: false,
            },
            None,
        );
    }
}

/// A carry from earlier slices must agree with the snapshot before using its tail.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures tail_anchor_rule(last, revision, allowed)))]
pub fn tail_anchored(last: Option<RevisionEdge>, revision: u64) -> bool {
    match last {
        None => true,
        Some(edge) => edge.revision == revision,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Continuity {
    pub boundary: u64,
    pub from: u64,
    pub to: u64,
    pub observed: RevisionSpan,
    pub with_start: RevisionSpan,
    pub at_start: RevisionSpan,
    pub tail_revision: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "RevisionEdge")]
struct RevisionEdgeWire {
    revision: u64,
    start: u64,
    end: u64,
}

impl From<RevisionEdge> for RevisionEdgeWire {
    // formal: no decision — Project the original edge fields to the wire record.
    fn from(edge: RevisionEdge) -> Self {
        Self {
            revision: edge.revision,
            start: edge.start,
            end: edge.end,
        }
    }
}

impl From<RevisionEdgeWire> for RevisionEdge {
    // formal: no decision — Restore each original edge field.
    fn from(wire: RevisionEdgeWire) -> Self {
        Self {
            revision: wire.revision,
            start: wire.start,
            end: wire.end,
        }
    }
}

impl Serialize for RevisionEdge {
    // formal: no decision — Encode each original RevisionEdge field through its wire record.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RevisionEdgeWire::from(*self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RevisionEdge {
    // formal: no decision — Restore the original RevisionEdge fields from its wire record.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RevisionEdgeWire::deserialize(deserializer).map(Into::into)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "RevisionSpan")]
struct RevisionSpanWire {
    first: Option<RevisionEdgeWire>,
    last: Option<RevisionEdgeWire>,
    broken: bool,
}

impl From<RevisionSpan> for RevisionSpanWire {
    // formal: no decision — Project the original optional edges and broken flag.
    fn from(span: RevisionSpan) -> Self {
        Self {
            first: span.first.map(Into::into),
            last: span.last.map(Into::into),
            broken: span.broken,
        }
    }
}

impl From<RevisionSpanWire> for RevisionSpan {
    // formal: no decision — Restore the original optional edges and broken flag.
    fn from(wire: RevisionSpanWire) -> Self {
        Self {
            first: wire.first.map(Into::into),
            last: wire.last.map(Into::into),
            broken: wire.broken,
        }
    }
}

impl Serialize for RevisionSpan {
    // formal: no decision — Encode each original RevisionSpan field through its wire record.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RevisionSpanWire::from(*self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RevisionSpan {
    // formal: no decision — Restore the original RevisionSpan fields from its wire record.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RevisionSpanWire::deserialize(deserializer).map(Into::into)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename = "Continuity")]
struct ContinuityWire {
    boundary: u64,
    from: u64,
    to: u64,
    observed: RevisionSpanWire,
    with_start: RevisionSpanWire,
    at_start: RevisionSpanWire,
    tail_revision: Option<u64>,
}

impl Serialize for Continuity {
    // formal: no decision — Encode every original continuity field in wire order.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ContinuityWire {
            boundary: self.boundary,
            from: self.from,
            to: self.to,
            observed: self.observed.into(),
            with_start: self.with_start.into(),
            at_start: self.at_start.into(),
            tail_revision: self.tail_revision,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Continuity {
    // formal: no decision — Restore each original continuity field from the wire record.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let wire = ContinuityWire::deserialize(deserializer)?;
        Ok(Self {
            boundary: wire.boundary,
            from: wire.from,
            to: wire.to,
            observed: wire.observed.into(),
            with_start: wire.with_start.into(),
            at_start: wire.at_start.into(),
            tail_revision: wire.tail_revision,
        })
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct EventScope<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CoverageDecision {
    pub complete: bool,
    pub keep_tail: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl Continuity {
    #[cfg_attr(verus_keep_ghost, verus_spec(decision => ensures
        merged_slice(*old(self), right, left_complete, right_complete, *final(self), decision),
    ))]
    pub fn merge_slice(
        &mut self,
        right: Self,
        left_complete: bool,
        right_complete: bool,
    ) -> CoverageDecision {
        let continuous = self.join(right);
        let keep_tail = match right.tail_revision {
            Some(revision) => tail_anchored(self.observed.last, revision),
            None => true,
        };
        CoverageDecision {
            complete: left_complete && right_complete && continuous && keep_tail,
            keep_tail,
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(scope_valid => ensures
        observed_edge(*old(self), created_at, edge, expected, actual, covered_to, kind, *final(self), scope_valid),
    ))]
    pub fn observe(
        &mut self,
        created_at: u64,
        edge: RevisionEdge,
        expected: EventScope<'_>,
        actual: EventScope<'_>,
        covered_to: u64,
        kind: UsageEventKind,
    ) -> bool {
        let owned = actual.sandbox == expected.sandbox && actual.owner == expected.owner;
        if edge.start == self.boundary && edge.end == self.boundary {
            if start_event(self.boundary, self.to, created_at, edge.start, edge.end) {
                if owned {
                    self.at_start.push(edge);
                } else {
                    self.at_start.broken = true;
                }
            }
            return true;
        }
        let from = self.from.max(created_at);
        let clipped_from = from.max(edge.start);
        let clipped_to = self.to.min(edge.end);
        let rejected = clipped_from < clipped_to
            && (clipped_from < covered_to || matches!(kind, UsageEventKind::Baseline));
        if !owned || rejected {
            return false;
        }
        if from < self.to && edge.start <= edge.end && from < edge.end && edge.start < self.to {
            self.observed.push(edge);
        }
        true
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        finalized_evidence(*old(self), *final(self)),
    ))]
    pub fn finish(&mut self) {
        let mut joined = self.at_start;
        joined.append(self.observed, None);
        self.with_start = joined;
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(ensures
        prepended_evidence(*old(self), prepared, *final(self)),
    ))]
    pub fn prepend(&mut self, prepared: Self) {
        if self.boundary == prepared.boundary {
            let mut combined = prepared.at_start;
            combined.append(self.at_start, None);
            self.at_start = combined;
            combined.append(self.observed, None);
            self.with_start = combined;
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures
        joined_continuity(*old(self), right, *final(self), complete),
    ))]
    pub fn join(&mut self, right: Self) -> bool {
        if self.to != right.from || right.boundary != right.from {
            return false;
        }
        self.observed.append(right.with_start, Some(right.boundary));
        self.to = right.to;
        !self.observed.broken
    }
}
