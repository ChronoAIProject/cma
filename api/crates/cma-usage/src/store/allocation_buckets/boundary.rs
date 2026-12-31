//! Compact exact fold inputs for partial UTC days. Daily numeric totals are never split.
use super::*;
use crate::allocation_bucket_coverage::{
    boundary_is_absent, bucket_prepared, capture_boundary, check_bucket_range, check_bucket_start,
    expand_boundary, retained_projection_prefix, validate_boundary_binding,
    validate_boundary_payload_size, validate_retained_prefix, BoundaryEvent, BoundarySource,
    PrefixBounds,
};
use crate::allocation_bucket_publication::PriorBoundary;
use crate::sandbox_usage::UsageEvent;
use mongodb::bson::{spec::BinarySubtype, Binary, Bson};
use serde::{ser::SerializeSeq, Serializer};
use sha2::{Digest, Sha256};
mod delta;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Boundary {
    pub(super) queried_to: u64,
    scope_valid: bool,
    events: Vec<BoundaryEvent>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    revision: u64,
    kind: crate::sandbox_usage::UsageEventKind,
    started_at: u64,
    ended_at: u64,
    allocation: Allocation,
}

#[derive(Deserialize)]
#[serde(rename = "Boundary", deny_unknown_fields)]
struct BoundaryWire {
    queried_to: u64,
    scope_valid: bool,
    events: Vec<Input>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Bound<T> {
    source_sha256: String,
    input: T,
}

#[derive(Serialize)]
#[serde(rename = "Boundary")]
struct BoundaryView<'a> {
    queried_to: u64,
    scope_valid: bool,
    events: InputView<'a>,
}

struct InputView<'a>(&'a [BoundaryEvent]);

impl Serialize for InputView<'_> {
    // formal: no decision — Stream the original compact wire fields in event order.
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut wire = serializer.serialize_seq(Some(self.0.len()))?;
        for event in self.0 {
            wire.serialize_element(&Input {
                revision: event.revision,
                kind: event.kind,
                started_at: event.started_at,
                ended_at: event.ended_at,
                allocation: event.allocation.clone(),
            })?;
        }
        wire.end()
    }
}

impl From<BoundaryWire> for Boundary {
    // formal: no decision — Project the retained wire fields in their original order.
    fn from(wire: BoundaryWire) -> Self {
        Self {
            queried_to: wire.queried_to,
            scope_valid: wire.scope_valid,
            events: wire
                .events
                .into_iter()
                .map(|event| BoundaryEvent {
                    revision: event.revision,
                    kind: event.kind,
                    started_at: event.started_at,
                    ended_at: event.ended_at,
                    allocation: event.allocation,
                })
                .collect(),
        }
    }
}

impl Boundary {
    // formal: no decision — Expose the original compact storage inputs for a publication comparison.
    pub(super) fn publication_input(&self) -> PriorBoundary<'_> {
        PriorBoundary {
            source: self.source(),
            events: &self.events,
        }
    }

    // formal: no decision — Project the retained cutoff and stored scope observation.
    fn source(&self) -> BoundarySource {
        BoundarySource {
            queried_to: self.queried_to,
            scope_valid: self.scope_valid,
        }
    }

    // formal: core — Expand the compact event fields and captured identity in their original order. | allocation_bucket_coverage::expand_boundary
    fn events(&self, state: &SandboxUsage) -> Vec<UsageEvent> {
        expand_boundary(state, &self.events)
    }

    // formal: core — Store the original cutoff, scope and compact event sequence selected by capture_boundary. | allocation_bucket_coverage::capture_boundary
    pub(super) fn new(
        state: &SandboxUsage,
        events: &[UsageEvent],
        day: u64,
        queried_to: u64,
    ) -> Self {
        let capture = capture_boundary(state, events, day, queried_to);
        Self {
            queried_to: capture.source.queried_to,
            scope_valid: capture.source.scope_valid,
            events: capture.events,
        }
    }

    // formal: core — Project the stored event coordinates to the exact prefix validation. | allocation_bucket_coverage::validate_retained_prefix
    fn validate(&self, bucket: &DayBucket) -> Result<()> {
        validate_retained_prefix(
            PrefixBounds {
                day: Range {
                    from: bucket.day,
                    to: bucket.day + DAY,
                },
                cutoff: bucket.total.range.to,
                observed: bucket.last_observed_at,
                revision: bucket.revision,
            },
            self.source(),
            &self.events,
        )
    }

    // formal: core — Encode the BSON envelope after the exact prefix check and apply the proved payload cap before hashing. | allocation_bucket_coverage::validate_boundary_payload_size
    pub(super) fn document(&self, bucket: &DayBucket, source: &Document) -> Result<Document> {
        self.validate(bucket)?;
        let bound = Bound {
            source_sha256: source
                .get_str("summary_sha256")
                .map_err(unavailable)?
                .into(),
            input: BoundaryView {
                queried_to: self.queried_to,
                scope_valid: self.scope_valid,
                events: InputView(&self.events),
            },
        };
        let bytes = mongodb::bson::serialize_to_vec(&bound).map_err(unavailable)?;
        validate_boundary_payload_size(bytes.len())?;
        Ok(doc! {
            "boundary_sha256": format!("{:x}", Sha256::digest(&bytes)),
            "boundary_record": Bson::Binary(Binary { subtype: BinarySubtype::Generic, bytes }),
        })
    }

    // formal: core — Use the proved absence, size and binding checks on the original BSON values, then validate the decoded event prefix. | allocation_bucket_coverage::validate_boundary_binding
    pub(super) fn read(document: &Document, bucket: &DayBucket) -> Result<Option<Self>> {
        if boundary_is_absent(
            document.contains_key("boundary_record"),
            document.contains_key("boundary_sha256"),
        ) {
            return Ok(None);
        }
        let bytes = document
            .get_binary_generic("boundary_record")
            .map_err(unavailable)?;
        validate_boundary_payload_size(bytes.len())?;
        validate_boundary_binding(
            document.get_str("boundary_sha256").map_err(unavailable)?,
            &format!("{:x}", Sha256::digest(bytes)),
        )?;
        let bound: Bound<BoundaryWire> =
            mongodb::bson::deserialize_from_slice(bytes).map_err(unavailable)?;
        validate_boundary_binding(
            &bound.source_sha256,
            document.get_str("summary_sha256").map_err(unavailable)?,
        )?;
        let boundary = Self::from(bound.input);
        boundary.validate(bucket)?;
        Ok(Some(boundary))
    }
}

impl DayBucket {
    // formal: core — Read the retained BSON summary and apply the exact boundary size and digest binding checks. | allocation_bucket_coverage::validate_boundary_binding
    pub fn read_boundary(document: &Document) -> Result<Self> {
        let mut bucket = Self::read_summary(document)?;
        bucket.boundary = Boundary::read(document, &bucket)?;
        Ok(bucket)
    }

    // formal: core — Project the retained cutoff, captured revision and live revision to bucket_prepared. | allocation_bucket_coverage::bucket_prepared
    pub fn boundary_prepared(&self, state: &SandboxUsage) -> bool {
        let Some(input) = &self.boundary else {
            return false;
        };
        bucket_prepared(
            self.day + DAY,
            self.revision,
            state.revision,
            self.last_observed_at,
            Some(input.source()),
        )
    }

    // formal: core — Apply the existing fold and prepend the stored continuity at the original day cut. | sandbox_metrics::allocation::midnight::Continuity::prepend
    fn project_with_start(
        &self,
        state: &SandboxUsage,
        events: &[UsageEvent],
        range: Range,
    ) -> allocation::Projection {
        let mut projection = allocation::project(state, events, range);
        projection.prepend_boundary(&self.total.projection);
        projection
    }

    // formal: core — Apply the range, source and retained-prefix rules before running the original allocation fold. | allocation_bucket_coverage::retained_projection_prefix
    pub fn project_boundary(
        &self,
        state: &SandboxUsage,
        range: Range,
    ) -> Result<Option<allocation::Projection>> {
        check_bucket_start(self.day, range.from)?;
        check_bucket_range(
            Range {
                from: self.day,
                to: self.day + DAY,
            },
            range,
        )?;
        if !self.validate_source(state)? {
            return Ok(None);
        }
        if !retained_projection_prefix(
            self.total.projection.continuity.is_some(),
            self.boundary.as_ref().map(Boundary::source),
            range.to,
            self.last_observed_at,
            self.revision,
            state.revision,
        ) {
            return Ok(None);
        }
        let Some(input) = &self.boundary else {
            return Ok(None);
        };
        let events = input.events(state);
        Ok(Some(self.project_with_start(state, &events, range)))
    }
}
