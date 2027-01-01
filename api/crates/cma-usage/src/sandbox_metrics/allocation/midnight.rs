use crate::sandbox_usage::UsageEventKind;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("midnight_spec.rs");

/// The revision and the original, unclipped interval observed in the ledger.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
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
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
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
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RevisionEdge { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RevisionEdge { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RevisionSpan { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RevisionSpan { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Continuity { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Continuity { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
