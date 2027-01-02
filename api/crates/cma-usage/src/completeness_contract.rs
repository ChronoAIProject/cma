//! Versioned shadow completeness evidence. Each statement binds one minute and basis.
use crate::rules::{completeness_scope, has_expected_predecessor, CompletenessScopeError};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

mod completeness_wire;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completeness_contract_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_ITEMS: usize = 256;
pub const MINUTE_MS: u64 = 60_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Number(pub u64);

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        let n = value.parse::<u64>().map_err(serde::de::Error::custom)?;
        if n > i64::MAX as u64 || n.to_string() != value {
            return Err(serde::de::Error::custom("invalid canonical decimal"));
        }
        Ok(Self(n))
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Basis {
    Allocated,
    Measured,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Dimension {
    Cpu,
    Memory,
    Disk,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Interval {
    pub start_ms: Number,
    pub end_ms: Number,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Resource {
    pub id: String,
    pub generation: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Owner {
    pub issuer: String,
    pub subject: String,
    pub kind: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Boundary {
    Minute,
    Birth,
    EpochStart,
    Retirement,
    EpochEnd,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Position {
    pub basis: Basis,
    pub stream_id: String,
    pub sequence: Number,
    pub digest: String,
}

/// Every slice is derived from one immutable authoritative lifecycle capture.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LifecycleSlice {
    pub interval: Interval,
    pub source_revision: Number,
    pub source_digest: String,
    pub compute: Option<Resource>,
    pub home: Option<Resource>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ContributionKind {
    Lifecycle,
    Residual,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    Observed,
    ObservedZero,
    Partial,
    Missing,
    Estimated,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct FactRef {
    pub stream_id: String,
    pub fact_id: String,
    pub event_id: String,
    pub event_digest: String,
    pub evidence_revision: Number,
}

/// A measured aggregate may cover multiple intervals. Its fact reference is
/// stored once here and reused by the applicable dimension contributions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Contribution {
    pub dimension: Dimension,
    pub resource: Resource,
    pub interval: Interval,
    pub kind: ContributionKind,
    pub binding_revisions: Vec<Number>,
    pub facts: Vec<String>,
    pub coverage: Coverage,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Statement {
    pub schema_version: u8,
    pub statement_id: String,
    pub revision: Number,
    pub previous_statement_digest: Option<String>,
    pub producer_namespace: String,
    pub sandbox_id: String,
    pub source_epoch: String,
    pub owner: Owner,
    pub basis: Basis,
    pub minute_start_ms: Number,
    pub scope: Interval,
    pub start_boundary: Boundary,
    pub end_boundary: Boundary,
    pub capture_revision: Number,
    pub projected_revision: Number,
    pub capture_through_ms: Number,
    pub measured_mapping_revision: Option<Number>,
    pub producer_hold: Option<String>,
    pub positions: Vec<Position>,
    pub timeline: Vec<LifecycleSlice>,
    pub facts: Vec<FactRef>,
    pub contributions: Vec<Contribution>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures uuid_decision_rule(value@, result)))]
fn uuid(value: &str) -> bool {
    crate::completeness_uuid::canonical_v4_uuid(value.as_bytes())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_decision_rule(value@, result)))]
pub(crate) fn digest(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 64 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), bytes.len() == 64, i <= 64,
            forall |j: int| 0 <= j < i ==> lower_hex(#[trigger] bytes@[j]),
        decreases 64 - i
    ))]
    while i < bytes.len() {
        if !matches!(bytes[i], b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == unicode_whitespace(c)))]
pub(crate) fn whitespace(c: char) -> bool {
    matches!(c, '\u{0009}'..='\u{000d}' | ' ' | '\u{0085}' | '\u{00a0}' | '\u{1680}'
        | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
        | '\u{205f}' | '\u{3000}')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == text_valid(value@)))]
pub(crate) fn text(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 256 {
        return false;
    }
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if whitespace(first) {
        return false;
    }
    let mut last = first;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            bytes@ == value.spec_bytes(), 0 < bytes.len() <= 256,
            value@.len() > 0, !unicode_whitespace(value@[0]),
            0 <= remaining(&chars).len() < value@.len(),
            remaining(&chars) == value@.skip(value@.len() - remaining(&chars).len()),
            last == value@[value@.len() - remaining(&chars).len() - 1],
            vstd::std_specs::iter::IteratorSpec::decrease(&chars) is Some,
        decreases remaining(&chars).len()
    ))]
    loop {
        match chars.next() {
            Some(next) => last = next,
            None => return !whitespace(last) && crate::report_validation::no_control(bytes),
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_valid(resource)))]
fn valid_resource(resource: &Resource) -> bool {
    text(&resource.id) && text(&resource.generation)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures required_condition_rule(condition, reason, result)))]
fn require(condition: bool, reason: &'static str) -> Result<(), &'static str> {
    if condition {
        Ok(())
    } else {
        Err(reason)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == hold_valid(value@)))]
fn hold(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant bytes@ == value.spec_bytes(), 0 < bytes.len() <= 128, i <= bytes.len(),
            forall |j: int| 0 <= j < i ==> hold_byte(#[trigger] bytes@[j]),
        decreases bytes.len() - i
    ))]
    while i < bytes.len() {
        if !matches!(bytes[i], b'a'..=b'z' | b'0'..=b'9' | b'_') {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures position_decision_rule(position, result)))]
fn valid_position(position: &Position) -> bool {
    uuid(&position.stream_id) && position.sequence.0 > 0 && digest(&position.digest)
}

mod expected_key {
    use super::{Dimension, Interval, Resource};
    #[cfg(verus_keep_ghost)]
    use vstd::prelude::*;

    #[cfg_attr(verus_keep_ghost, verus_verify)]
    pub struct Expected<'a> {
        pub dimension: Dimension,
        pub resource: &'a Resource,
        pub interval: &'a Interval,
    }
}

use expected_key::Expected;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slice_decision_rule(slice, cursor, end, previous, capture, result)))]
fn valid_slice(slice: &LifecycleSlice, cursor: u64, end: u64, previous: u64, capture: u64) -> bool {
    slice.interval.start_ms.0 == cursor
        && cursor < slice.interval.end_ms.0
        && slice.interval.end_ms.0 <= end
        && previous < slice.source_revision.0
        && slice.source_revision.0 <= capture
        && digest(&slice.source_digest)
        && match slice.compute.as_ref() {
            Some(resource) => valid_resource(resource),
            None => true,
        }
        && match slice.home.as_ref() {
            Some(resource) => valid_resource(resource),
            None => true,
        }
}

impl Statement {
    /// The caller supplies JSON parsed at its strict wire boundary. Re-serialization
    /// checks explicit nullable fields and the exact canonical scalar representation.
    // formal: blocked — Serde JSON conversion supplies the typed statement and canonical-shape comparison to validate_decoded. | completeness_contract::completeness_wire_shape_and_refusal_order
    pub fn from_value(value: serde_json::Value) -> Result<Self, &'static str> {
        let statement: Self =
            serde_json::from_value(value.clone()).map_err(|_| "invalid_statement")?;
        let canonical = serde_json::to_value(&statement).map_err(|_| "invalid_statement")? == value;
        statement.validate_decoded(canonical)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures decoded_rule(&self, canonical, &result)))]
    fn validate_decoded(self, canonical: bool) -> Result<Self, &'static str> {
        require(canonical, "noncanonical_statement_shape")?;
        self.validate()?;
        Ok(self)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures statement_rule(self, result)))]
    pub fn validate(&self) -> Result<(), &'static str> {
        let expected = self.prepare_validation()?;
        self.validate_facts_and_contributions(&expected)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepare_rule(self, result)))]
    fn prepare_validation(&self) -> Result<Vec<Expected<'_>>, &'static str> {
        self.validate_header()?;
        self.validate_positions()?;
        self.expected_contributions()
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures header_rule(self, result)))]
    fn validate_header(&self) -> Result<(), &'static str> {
        require(
            self.schema_version == 1
                && uuid(&self.statement_id)
                && uuid(&self.source_epoch)
                && self.revision.0 > 0
                && text(&self.producer_namespace)
                && text(&self.sandbox_id)
                && text(&self.owner.issuer)
                && text(&self.owner.subject)
                && text(&self.owner.kind),
            "invalid_statement_identity",
        )?;
        require(
            has_expected_predecessor(self.revision.0, self.previous_statement_digest.is_some())
                && match self.previous_statement_digest.as_ref() {
                    Some(value) => digest(value),
                    None => true,
                },
            "invalid_statement_predecessor",
        )?;
        let minute_end = match completeness_scope(
            self.minute_start_ms.0,
            self.scope.start_ms.0,
            self.scope.end_ms.0,
        ) {
            Ok(end) => end,
            Err(CompletenessScopeError::MinuteOverflow) => return Err("invalid_minute"),
            Err(CompletenessScopeError::Scope) => return Err("invalid_minute_scope"),
        };
        require(
            match self.start_boundary {
                Boundary::Minute => self.scope.start_ms.0 == self.minute_start_ms.0,
                Boundary::Birth | Boundary::EpochStart => true,
                _ => false,
            } && match self.end_boundary {
                Boundary::Minute => self.scope.end_ms.0 == minute_end,
                Boundary::Retirement | Boundary::EpochEnd => true,
                _ => false,
            },
            "invalid_scope_boundary",
        )?;
        require(
            self.capture_revision.0 > 0
                && self.projected_revision.0 == self.capture_revision.0
                && self.capture_through_ms.0 >= self.scope.end_ms.0,
            "incomplete_capture_projection",
        )?;
        require(
            match self.producer_hold.as_ref() {
                Some(reason) => hold(reason),
                None => true,
            },
            "invalid_producer_hold",
        )
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures positions_rule(self, result)))]
    fn validate_positions(&self) -> Result<(), &'static str> {
        let measured = matches!(self.basis, Basis::Measured);
        require(
            self.positions.len() == if measured { 2 } else { 1 },
            "invalid_stream_positions",
        )?;
        let allocated = &self.positions[0];
        require(
            matches!(allocated.basis, Basis::Allocated) && valid_position(allocated),
            "invalid_stream_positions",
        )?;
        if measured {
            let measured_position = &self.positions[1];
            require(
                matches!(measured_position.basis, Basis::Measured)
                    && valid_position(measured_position)
                    && allocated.stream_id != measured_position.stream_id,
                "invalid_stream_positions",
            )?;
        }
        require(
            measured == self.measured_mapping_revision.is_some(),
            "invalid_stream_positions",
        )
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expected_rule(self, result)))]
    fn expected_contributions(&self) -> Result<Vec<Expected<'_>>, &'static str> {
        require(
            !self.timeline.is_empty() && self.timeline.len() <= MAX_ITEMS,
            "invalid_timeline_bound",
        )?;
        let mut cursor = self.scope.start_ms.0;
        let mut previous = 0;
        let mut expected = Vec::new();
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= self.timeline.len(), 0 < self.timeline.len() <= 256,
                timeline_prefix(self, index as int, cursor, previous),
                expected_keys(self.timeline@.take(index as int), expected@),
            decreases self.timeline.len() - index
        ))]
        while index < self.timeline.len() {
            let slice = &self.timeline[index];
            require(
                valid_slice(
                    slice,
                    cursor,
                    self.scope.end_ms.0,
                    previous,
                    self.capture_revision.0,
                ),
                "invalid_lifecycle_timeline",
            )?;
            let _before = expected.len();
            if let Some(resource) = slice.compute.as_ref() {
                expected.push(Expected {
                    dimension: Dimension::Cpu,
                    resource,
                    interval: &slice.interval,
                });
                expected.push(Expected {
                    dimension: Dimension::Memory,
                    resource,
                    interval: &slice.interval,
                });
            }
            if let Some(resource) = slice.home.as_ref() {
                expected.push(Expected {
                    dimension: Dimension::Disk,
                    resource,
                    interval: &slice.interval,
                });
            }
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn extend_timeline(s: &Statement, i: usize, cursor: u64, previous: u64)
                    requires
                        i < s.timeline@.len(),
                        timeline_prefix(s, i as int, cursor, previous),
                        slice_valid(&s.timeline@[i as int], cursor, s.scope.end_ms.0, previous, s.capture_revision.0),
                    ensures timeline_prefix(s, i as int + 1, s.timeline@[i as int].interval.end_ms.0,
                        s.timeline@[i as int].source_revision.0),
                {
                // Only the position of each slice matters here, not what makes a slice valid.
                hide(slice_valid);
                assert(predecessor_end(s, i as int + 1) == s.timeline@[i as int].interval.end_ms.0);
                assert(predecessor_revision(s, i as int + 1) == s.timeline@[i as int].source_revision.0);
                assert forall |j: int| 0 <= j < i as int + 1 implies #[trigger] slice_valid(
                    &s.timeline@[j], predecessor_end(s, j), s.scope.end_ms.0,
                    predecessor_revision(s, j), s.capture_revision.0,
                ) by {
                    if j == i as int {
                        assert(cursor == predecessor_end(s, j));
                        assert(previous == predecessor_revision(s, j));
                    }
                }
                }

                proof fn extend_expected(slices: Seq<LifecycleSlice>, i: usize, keys: Seq<Expected<'_>>, before: usize)
                    requires
                        i < slices.len(),
                        expected_keys(slices.take(i as int), keys.take(before as int)),
                        keys.skip(before as int).map_values(|k: Expected<'_>| (k.dimension, *k.resource, *k.interval)) =~= slice_keys(slices[i as int]),
                        before <= keys.len(),
                    ensures expected_keys(slices.take(i as int + 1), keys),
                {
                    let prefix = slices.take(i as int + 1);
                    assert(prefix.drop_last() =~= slices.take(i as int));
                    assert(prefix.last() == slices[i as int]);
                    assert(keys.take(before as int) + keys.skip(before as int) =~= keys);
                    reveal_with_fuel(expected_sequence, 2);
                }

                extend_timeline(self, index, cursor, previous);
                extend_expected(self.timeline@, index, expected@, _before);
            }
            previous = slice.source_revision.0;
            cursor = slice.interval.end_ms.0;
            index += 1;
        }
        require(cursor == self.scope.end_ms.0, "lifecycle_gap")?;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { assert(self.timeline@.take(index as int) =~= self.timeline@); }
        Ok(expected)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fact_contribution_rule(self, expected@, result)))]
    fn validate_facts_and_contributions(
        &self,
        expected: &[Expected<'_>],
    ) -> Result<(), &'static str> {
        self.validated_fact_stream()?;
        self.validate_contribution_rows(expected)?;
        validate_overlaps(&self.contributions)?;
        validate_lifecycle_coverage(&self.contributions, expected)?;
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires canonical_fact_prefix(self.facts@, self.facts.len() as int)
        ensures rows_rule(self, expected@, result)
    ))]
    fn validate_contribution_rows(&self, expected: &[Expected<'_>]) -> Result<(), &'static str> {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= self.contributions.len(),
                canonical_fact_prefix(self.facts@, self.facts.len() as int),
                rows_prefix(self, expected@, index as int),
            decreases self.contributions.len() - index
        ))]
        while index < self.contributions.len() {
            let result = self.validate_contribution_row(expected, index);
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn row_refused(s: &Statement, expected: Seq<Expected<'_>>, i: int, reason: &'static str)
                    requires 0 <= i < s.contributions@.len(), rows_prefix(s, expected, i),
                        contribution_refusal(s, expected, i) == Err(reason),
                    ensures rows_rule(s, expected, Err(reason)),
                {
                    assert(exists |j: int| 0 <= j < s.contributions@.len()
                        && #[trigger] contribution_refusal(s, expected, j) == Err(reason) && rows_prefix(s, expected, j));
                }

                if let Err(reason) = result {
                    row_refused(self, expected@, index as int, reason);
                }
            }
            result?;
            index += 1;
        }
        Ok(())
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        requires index < self.contributions.len(), canonical_fact_prefix(self.facts@, self.facts.len() as int)
        ensures row_decision_rule(self, expected@, index as int, result)
    ))]
    fn validate_contribution_row(
        &self,
        expected: &[Expected<'_>],
        index: usize,
    ) -> Result<(), &'static str> {
        let contribution = &self.contributions[index];
        let key = Expected {
            dimension: contribution.dimension,
            resource: &contribution.resource,
            interval: &contribution.interval,
        };
        validate_contribution_shape(contribution, self.scope.start_ms.0, self.scope.end_ms.0)?;
        validate_contribution_membership(
            contribution,
            self.basis,
            find_expected(expected, &key),
            find_lifecycle(&self.contributions[..index], &key),
        )?;
        validate_fact_links(&contribution.facts, &self.facts)
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fact_stream_rule(self, result)))]
    fn validated_fact_stream(&self) -> Result<(), &'static str> {
        require(
            self.facts.len() <= MAX_ITEMS && self.contributions.len() <= 3 * MAX_ITEMS,
            "statement_item_bound",
        )?;
        let mut index = 1;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant 1 <= index, (index <= self.facts.len() || index == 1), self.facts.len() <= 256,
                self.contributions.len() <= 768,
                canonical_fact_prefix(self.facts@, index as int),
            decreases self.facts.len() as int - index
        ))]
        while index < self.facts.len() {
            require(
                utf8_before(&self.facts[index - 1].fact_id, &self.facts[index].fact_id),
                "noncanonical_fact_set",
            )?;
            index += 1;
        }
        if self.positions.is_empty() {
            return Err("invalid_stream_positions");
        }
        let target = &self.positions[self.positions.len() - 1].stream_id;
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= self.facts.len(), self.facts.len() <= 256, self.contributions.len() <= 768,
                self.positions.len() > 0, target == &self.positions@.last().stream_id,
                canonical_fact_prefix(self.facts@, self.facts.len() as int),
                forall |i: int| 0 <= i < index ==> fact_valid(&#[trigger] self.facts@[i], target@),
            decreases self.facts.len() - index
        ))]
        while index < self.facts.len() {
            require(
                valid_fact(&self.facts[index], target),
                "invalid_fact_reference",
            )?;
            index += 1;
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fact_decision_rule(fact, target@, result)))]
fn valid_fact(fact: &FactRef, target: &String) -> bool {
    fact.stream_id == *target
        && uuid(&fact.fact_id)
        && uuid(&fact.event_id)
        && digest(&fact.event_digest)
        && fact.evidence_revision.0 > 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == lex_before(left.spec_bytes(), right.spec_bytes())))]
fn utf8_before(left: &str, right: &str) -> bool {
    matches!(compare_utf8(left, right), std::cmp::Ordering::Less)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures utf8_order(left_text.spec_bytes(), right_text.spec_bytes(), result)))]
fn compare_utf8(left_text: &str, right_text: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let left = left_text.as_bytes();
    let right = right_text.as_bytes();
    let common = left.len().min(right.len());
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= common, left@ == left_text.spec_bytes(), right@ == right_text.spec_bytes(),
            common <= left.len(), common <= right.len(), (common == left.len() || common == right.len()),
            forall |j: int| 0 <= j < i ==> #[trigger] left@[j] == right@[j],
        decreases common - i
    ))]
    while i < common {
        if left[i] != right[i] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                proof fn lex_witness(left: Seq<u8>, right: Seq<u8>, i: int)
                    requires 0 <= i < left.len(), i < right.len(), left[i] != right[i], shared_prefix(left, right, i),
                    ensures lex_before(left, right) == (left[i] < right[i]),
                {
                    if left[i] < right[i] {
                        assert(exists |j: int| 0 <= j < left.len() && j < right.len() && #[trigger] left[j] < right[j]
                            && shared_prefix(left, right, j));
                    } else {
                        assert forall |j: int| 0 <= j < left.len() && j < right.len() && #[trigger] left[j] < right[j]
                        implies !shared_prefix(left, right, j) by {
                            if j < i {
                                assert(left[j] == right[j]);
                            } else if i < j {
                                assert(!shared_prefix(left, right, j));
                            }
                        }
                    }
                }

                lex_witness(left@, right@, i as int);
                lex_witness(right@, left@, i as int);
            }
            return if left[i] < right[i] {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn utf8_common_prefix(left: Seq<u8>, right: Seq<u8>, common: int)
            requires 0 <= common <= left.len(), common <= right.len(),
                common == left.len() || common == right.len(), shared_prefix(left, right, common),
            ensures lex_before(left, right) == (left.len() < right.len()),
                lex_before(right, left) == (right.len() < left.len()),
                (left == right) == (left.len() == right.len()),
        {
            if left.len() == right.len() {
                assert(left =~= right);
            }
        }

        utf8_common_prefix(left@, right@, common as int);
    }
    if left.len() < right.len() {
        Ordering::Less
    } else if left.len() > right.len() {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures contribution_shape_rule(c, start, end, result)))]
fn validate_contribution_shape(c: &Contribution, start: u64, end: u64) -> Result<(), &'static str> {
    require(
        valid_resource(&c.resource)
            && start <= c.interval.start_ms.0
            && c.interval.start_ms.0 < c.interval.end_ms.0
            && c.interval.end_ms.0 <= end,
        "invalid_contribution",
    )?;
    let mut i = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            contribution_interval_valid(c, start, end),
            1 <= i, (i <= c.facts.len() || i == 1),
            contribution_fact_prefix(c.facts@, i as int),
        decreases c.facts.len() as int - i
    ))]
    while i < c.facts.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            proof fn contribution_fact_step(facts: Seq<String>, index: int)
                requires 1 <= index < facts.len(), contribution_fact_prefix(facts, index),
                ensures
                    lex_before(encode_utf8(facts[index - 1]@), encode_utf8(facts[index]@))
                        ==> contribution_fact_prefix(facts, index + 1),
                    contribution_fact_prefix(facts, facts.len() as int)
                        ==> lex_before(encode_utf8(facts[index - 1]@), encode_utf8(facts[index]@)),
            {
                let adjacent = lex_before(encode_utf8(facts[index - 1]@), encode_utf8(facts[index]@));
                if adjacent {
                    assert forall |j: int| 1 <= j < index + 1 implies lex_before(
                        encode_utf8(facts[j - 1]@), encode_utf8((#[trigger] facts[j])@),
                    ) by {
                        if j < index {
                            assert(lex_before(encode_utf8(facts[j - 1]@), encode_utf8(facts[j]@)));
                        } else {
                            assert(j == index);
                        }
                    };
                    assert(contribution_fact_prefix(facts, index + 1));
                }
                if contribution_fact_prefix(facts, facts.len() as int) {
                    assert(adjacent);
                }
            }

            contribution_fact_step(c.facts@, i as int);
        }
        require(
            utf8_before(&c.facts[i - 1], &c.facts[i]),
            "invalid_contribution",
        )?;
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        if c.facts@.len() == 0 {
            assert(contribution_fact_prefix(c.facts@, 0));
        } else {
            assert(i as int == c.facts@.len() as int);
        }
        assert(contribution_fact_prefix(c.facts@, c.facts@.len() as int));
    }
    require(
        valid_revisions(&c.binding_revisions),
        "invalid_contribution",
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == revision_prefix(revisions@, revisions.len() as int)))]
fn valid_revisions(revisions: &[Number]) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= revisions.len(), revision_prefix(revisions@, i as int),
        decreases revisions.len() - i
    ))]
    while i < revisions.len() {
        let revision = revisions[i].0;
        if revision == 0 || (i != 0 && revisions[i - 1].0 >= revision) {
            return false;
        }
        i += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures contribution_membership_rule(c, basis, expected, used, result)))]
fn validate_contribution_membership(
    c: &Contribution,
    basis: Basis,
    expected: bool,
    used: bool,
) -> Result<(), &'static str> {
    match c.kind {
        ContributionKind::Lifecycle => {
            require(expected && !used, "unexpected_or_duplicate_contribution")?
        }
        ContributionKind::Residual => require(
            matches!(basis, Basis::Measured) && !expected && !c.facts.is_empty(),
            "invalid_residual_contribution",
        )?,
    }
    require(
        matches!(c.coverage, Coverage::Missing | Coverage::Unresolved) || !c.facts.is_empty(),
        "coverage_without_fact",
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == expected_match(left, right)))]
fn same_expected(left: &Expected<'_>, right: &Expected<'_>) -> bool {
    left.interval.start_ms.0 == right.interval.start_ms.0
        && left.interval.end_ms.0 == right.interval.end_ms.0
        && same_dimension(left.dimension, right.dimension)
        && same_resource(left.resource, right.resource)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures dimension_identity_rule(left, right, result)))]
fn same_dimension(left: Dimension, right: Dimension) -> bool {
    matches!(
        (left, right),
        (Dimension::Cpu, Dimension::Cpu)
            | (Dimension::Memory, Dimension::Memory)
            | (Dimension::Disk, Dimension::Disk)
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == resource_same(left, right)))]
fn same_resource(left: &Resource, right: &Resource) -> bool {
    left.id == right.id && left.generation == right.generation
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == expected_contains(expected@, key)))]
fn find_expected(expected: &[Expected<'_>], key: &Expected<'_>) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= expected.len(),
            forall |j: int| 0 <= j < i ==> !expected_match(&#[trigger] expected@[j], key),
        decreases expected.len() - i
    ))]
    while i < expected.len() {
        if same_expected(&expected[i], key) {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == lifecycle_contains(rows@, key)))]
fn find_lifecycle(rows: &[Contribution], key: &Expected<'_>) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= rows.len(),
            forall |j: int| 0 <= j < i ==> !lifecycle_match(&#[trigger] rows@[j], key),
        decreases rows.len() - i
    ))]
    while i < rows.len() {
        let c = &rows[i];
        if matches!(c.kind, ContributionKind::Lifecycle)
            && same_expected(
                &Expected {
                    dimension: c.dimension,
                    resource: &c.resource,
                    interval: &c.interval,
                },
                key,
            )
        {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires canonical_fact_prefix(facts@, facts.len() as int)
    ensures result == contains_fact(facts@, id@)
))]
fn find_fact(facts: &[FactRef], id: &str) -> bool {
    let mut low = 0;
    let mut high = facts.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            low <= high <= facts.len(),
            canonical_fact_prefix(facts@, facts.len() as int),
            forall |i: int| 0 <= i < facts.len() && (i < low || high <= i)
                ==> (#[trigger] facts@[i]).fact_id@ != id@,
        decreases high - low
    ))]
    while low < high {
        let mid = low + (high - low) / 2;
        match compare_utf8(&facts[mid].fact_id, id) {
            std::cmp::Ordering::Equal => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    proof fn utf8_equal(a: Seq<char>, b: Seq<char>)
                        requires encode_utf8(a) == encode_utf8(b),
                        ensures a == b,
                    {
                        vstd::utf8::encode_utf8_decode_utf8(a);
                        vstd::utf8::encode_utf8_decode_utf8(b);
                    }

                    utf8_equal(facts@[mid as int].fact_id@, id@);
                }
                return true;
            }
            std::cmp::Ordering::Less => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    proof fn lex_transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
                        requires lex_before(a, b), lex_before(b, c)
                        ensures lex_before(a, c)
                    {
                        let i = if a.len() < b.len() && shared_prefix(a, b, a.len() as int) {
                            a.len() as int
                        } else {
                            choose |i: int| 0 <= i < a.len() && i < b.len() && #[trigger] a[i] < b[i] && shared_prefix(a, b, i)
                        };
                        let j = if b.len() < c.len() && shared_prefix(b, c, b.len() as int) {
                            b.len() as int
                        } else {
                            choose |j: int| 0 <= j < b.len() && j < c.len() && #[trigger] b[j] < c[j] && shared_prefix(b, c, j)
                        };
                        let first = if i < j { i } else { j };
                        assert(shared_prefix(a, c, first)) by {
                            assert forall |k: int| 0 <= k < first implies #[trigger] a[k] == c[k] by {
                                assert(a[k] == b[k] && b[k] == c[k]);
                            }
                        }
                        if first < a.len() {
                            assert(0 <= first < a.len() && first < c.len() && a[first] < c[first]) by {
                                if i < j {
                                    assert(a[i] < b[i] && b[i] == c[i]);
                                } else if j < i {
                                    assert(a[j] == b[j] && b[j] < c[j]);
                                } else {
                                    assert(a[i] < b[i] && b[i] < c[i]);
                                }
                            }
                            assert(exists |i: int| 0 <= i < a.len() && i < c.len() && #[trigger] a[i] < c[i]
                                && shared_prefix(a, c, i));
                        }
                    }

                    proof fn fact_precedes(facts: Seq<FactRef>, low: int, high: int)
                        requires 0 <= low < high < facts.len(), canonical_fact_prefix(facts, facts.len() as int)
                        ensures lex_before(encode_utf8(facts[low].fact_id@), encode_utf8(facts[high].fact_id@))
                        decreases high - low
                    {
                        assert(lex_before(encode_utf8(facts[high - 1].fact_id@), encode_utf8(facts[high].fact_id@)));
                        if low < high - 1 {
                            fact_precedes(facts, low, high - 1);
                            lex_transitive(encode_utf8(facts[low].fact_id@), encode_utf8(facts[high - 1].fact_id@),
                                encode_utf8(facts[high].fact_id@));
                        }
                    }

                    proof fn exclude_lower(facts: Seq<FactRef>, id: Seq<char>, mid: usize)
                        requires mid < facts.len(), canonical_fact_prefix(facts, facts.len() as int),
                            lex_before(encode_utf8(facts[mid as int].fact_id@), encode_utf8(id)),
                        ensures forall |i: int| 0 <= i <= mid ==> (#[trigger] facts[i]).fact_id@ != id,
                    {
                        assert forall |i: int| 0 <= i <= mid implies (#[trigger] facts[i]).fact_id@ != id by {
                            if i < mid {
                                fact_precedes(facts, i, mid as int);
                                lex_transitive(encode_utf8(facts[i].fact_id@), encode_utf8(facts[mid as int].fact_id@),
                                    encode_utf8(id));
                            }
                        }
                    }

                    exclude_lower(facts@, id@, mid);
                }
                low = mid + 1;
            }
            std::cmp::Ordering::Greater => {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    proof fn upper_lex_transitive(a: Seq<u8>, b: Seq<u8>, c: Seq<u8>)
                        requires lex_before(a, b), lex_before(b, c)
                        ensures lex_before(a, c)
                    {
                        let i = if a.len() < b.len() && shared_prefix(a, b, a.len() as int) {
                            a.len() as int
                        } else {
                            choose |i: int| 0 <= i < a.len() && i < b.len() && #[trigger] a[i] < b[i] && shared_prefix(a, b, i)
                        };
                        let j = if b.len() < c.len() && shared_prefix(b, c, b.len() as int) {
                            b.len() as int
                        } else {
                            choose |j: int| 0 <= j < b.len() && j < c.len() && #[trigger] b[j] < c[j] && shared_prefix(b, c, j)
                        };
                        let first = if i < j { i } else { j };
                        assert(shared_prefix(a, c, first)) by {
                            assert forall |k: int| 0 <= k < first implies #[trigger] a[k] == c[k] by {
                                assert(a[k] == b[k] && b[k] == c[k]);
                            }
                        }
                        if first < a.len() {
                            assert(0 <= first < a.len() && first < c.len() && a[first] < c[first]) by {
                                if i < j {
                                    assert(a[i] < b[i] && b[i] == c[i]);
                                } else if j < i {
                                    assert(a[j] == b[j] && b[j] < c[j]);
                                } else {
                                    assert(a[i] < b[i] && b[i] < c[i]);
                                }
                            }
                            assert(exists |i: int| 0 <= i < a.len() && i < c.len() && #[trigger] a[i] < c[i]
                                && shared_prefix(a, c, i));
                        }
                    }

                    proof fn upper_fact_precedes(facts: Seq<FactRef>, low: int, high: int)
                        requires 0 <= low < high < facts.len(), canonical_fact_prefix(facts, facts.len() as int)
                        ensures lex_before(encode_utf8(facts[low].fact_id@), encode_utf8(facts[high].fact_id@))
                        decreases high - low
                    {
                        assert(lex_before(encode_utf8(facts[high - 1].fact_id@), encode_utf8(facts[high].fact_id@)));
                        if low < high - 1 {
                            upper_fact_precedes(facts, low, high - 1);
                            upper_lex_transitive(encode_utf8(facts[low].fact_id@), encode_utf8(facts[high - 1].fact_id@),
                                encode_utf8(facts[high].fact_id@));
                        }
                    }

                    proof fn exclude_upper(facts: Seq<FactRef>, id: Seq<char>, mid: usize)
                        requires mid < facts.len(), canonical_fact_prefix(facts, facts.len() as int),
                            lex_before(encode_utf8(id), encode_utf8(facts[mid as int].fact_id@)),
                        ensures forall |i: int| mid <= i < facts.len() ==> (#[trigger] facts[i]).fact_id@ != id,
                    {
                        assert forall |i: int| mid <= i < facts.len() implies (#[trigger] facts[i]).fact_id@ != id by {
                            if mid < i {
                                upper_fact_precedes(facts, mid as int, i);
                                upper_lex_transitive(encode_utf8(id), encode_utf8(facts[mid as int].fact_id@),
                                    encode_utf8(facts[i].fact_id@));
                            }
                        }
                    }

                    exclude_upper(facts@, id@, mid);
                }
                high = mid;
            }
        }
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires canonical_fact_prefix(facts@, facts.len() as int)
    ensures result == if fact_links_valid(ids@, facts@, ids.len() as int) { Ok(()) } else { Err("unknown_fact_reference") }
))]
fn validate_fact_links(ids: &[String], facts: &[FactRef]) -> Result<(), &'static str> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= ids.len(), canonical_fact_prefix(facts@, facts.len() as int),
            fact_links_valid(ids@, facts@, i as int),
        decreases ids.len() - i
    ))]
    while i < ids.len() {
        require(find_fact(facts, &ids[i]), "unknown_fact_reference")?;
        i += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == pair_overlaps(left, right)))]
fn overlaps(left: &Contribution, right: &Contribution) -> bool {
    left.interval.start_ms.0 < right.interval.end_ms.0
        && right.interval.start_ms.0 < left.interval.end_ms.0
        && same_dimension(left.dimension, right.dimension)
        && same_resource(&left.resource, &right.resource)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == overlaps_prior(rows@, row)))]
fn overlaps_earlier(rows: &[Contribution], row: &Contribution) -> bool {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= rows.len(),
            forall |j: int| 0 <= j < i ==> !pair_overlaps(&#[trigger] rows@[j], row),
        decreases rows.len() - i
    ))]
    while i < rows.len() {
        if overlaps(&rows[i], row) {
            return true;
        }
        i += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures overlap_rule(rows@, result)))]
fn validate_overlaps(rows: &[Contribution]) -> Result<(), &'static str> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= rows.len(), no_overlap_prefix(rows@, i as int),
        decreases rows.len() - i
    ))]
    while i < rows.len() {
        require(
            !overlaps_earlier(&rows[..i], &rows[i]),
            "overlapping_contributions",
        )?;
        i += 1;
    }
    Ok(())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_coverage_rule(rows@, expected@, result)))]
fn validate_lifecycle_coverage(
    rows: &[Contribution],
    expected: &[Expected<'_>],
) -> Result<(), &'static str> {
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= expected.len(), lifecycle_coverage(rows@, expected@, i as int),
        decreases expected.len() - i
    ))]
    while i < expected.len() {
        require(
            find_lifecycle(rows, &expected[i]),
            "incomplete_contributor_set",
        )?;
        i += 1;
    }
    Ok(())
}
