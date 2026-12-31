//! Disposable daily and hourly projections over the allocated ledger.
mod boundary;
mod materialize;
mod reads;
mod schema;
mod summary;

use super::usage_reports::expires;
use crate::{
    sandbox_metrics::{allocation, MetricsError, Range, Result},
    sandbox_usage::{Allocation, SandboxUsage},
};
pub use materialize::build_covered;
use mongodb::bson::{doc, Document};
pub use reads::read_bucket_page;
use serde::{Deserialize, Serialize};

pub const COLLECTION: &str = "sandbox_usage_allocation_buckets_v1";
pub const DAY: u64 = 86_400;
pub const HOUR: u64 = 3600;
const MAX_BUCKET_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slice {
    pub range: Range,
    pub projection: allocation::Projection,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DayBucket {
    version: u32,
    sandbox_id: String,
    owner: String,
    revision: u64,
    source_seq: u64,
    source_revision: u64,
    allocation: Allocation,
    created_at: u64,
    tracking_started_at: u64,
    complete_lifecycle: bool,
    last_observed_at: u64,
    day: u64,
    total: Slice,
    hours: Vec<Slice>,
    // Boundary inputs have their own digest and are excluded from summary IO.
    #[serde(skip)]
    boundary: Option<boundary::Boundary>,
}

impl DayBucket {
    pub fn total(&self) -> &Slice {
        &self.total
    }

    pub fn hours(&self) -> &[Slice] {
        &self.hours
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn last_observed_at(&self) -> u64 {
        self.last_observed_at
    }

    pub fn has_boundary(&self) -> bool {
        self.boundary.is_some()
    }

    pub fn key(&self) -> String {
        format!("{}:{}", self.sandbox_id, self.day)
    }

    /// Check whether publication may replace this bucket under its worker fence.
    pub fn may_replace(
        &self,
        bucket: &Self,
        existing: &Document,
        document: &Document,
    ) -> Result<bool> {
        let current_projection = existing
            .get("projection_version")
            .is_some_and(|version| !matches!(version, mongodb::bson::Bson::Int32(1 | 2)));
        if self.owner != bucket.owner
            || self.created_at != bucket.created_at
            || self.tracking_started_at != bucket.tracking_started_at
            || self.revision > bucket.revision
            || self.last_observed_at > bucket.last_observed_at
            || self.source_seq > bucket.source_seq
            || self.source_revision > bucket.source_revision
        {
            return Err(MetricsError::Unavailable);
        }
        let baseline_matches = self.baseline_matches(bucket.revision, bucket.complete_lifecycle)?;
        if baseline_matches && self.total.range.to > bucket.total.range.to {
            // A concurrent lane has already prepared more coverage.
            // Keep it; the reader still verifies its captured revision.
            return Ok(false);
        }
        if self.revision == bucket.revision
            && (self.source_seq != bucket.source_seq
                || self.source_revision != bucket.source_revision
                || self.allocation != bucket.allocation
                || self.last_observed_at != bucket.last_observed_at
                // A bucket written before the continuity fix can have different
                // totals at the same source revision and exact coverage range.
                || (self.total.range == bucket.total.range
                    && current_projection
                    && (existing.get("content_sha256") != document.get("content_sha256")
                        || existing.get("revision_evidence_sha256")
                            != document.get("revision_evidence_sha256"))))
        {
            return Err(MetricsError::Unavailable);
        }
        if self.revision == bucket.revision
            && current_projection
            && self
                .boundary
                .as_ref()
                .zip(bucket.boundary.as_ref())
                .is_some_and(|(prior, next)| {
                    prior.queried_to > next.queried_to
                        || (prior.queried_to == next.queried_to && prior != next)
                })
        {
            return Err(MetricsError::Unavailable);
        }
        Ok(true)
    }

    // formal: core — Project the original stored and live revision and lifecycle flags. | allocation_bucket_coverage::baseline_change
    fn baseline_matches(&self, revision: u64, complete_lifecycle: bool) -> Result<bool> {
        crate::allocation_bucket_coverage::baseline_change(
            (self.revision, self.complete_lifecycle),
            (revision, complete_lifecycle),
        )
    }

    // formal: core — Project the stored source row and pass the live row to the proved source decision before checking historical coverage. | allocation_bucket_coverage::historical_coverage
    pub fn validate_source(&self, state: &SandboxUsage) -> Result<bool> {
        use crate::allocation_bucket_coverage::{
            historical_coverage, retained_source, AllocationSource, RetainedCoverage,
        };
        let bucket = RetainedCoverage {
            source: AllocationSource {
                sandbox: &self.sandbox_id,
                owner: &self.owner,
                created: self.created_at,
                tracking: self.tracking_started_at,
                observed: self.last_observed_at,
                revision: self.revision,
                sequence: self.source_seq,
                source_revision: self.source_revision,
                complete_lifecycle: self.complete_lifecycle,
                allocation: &self.allocation,
            },
            projected_tail: self.total.projection.period.projected_tail_seconds,
        };
        if let Some(reusable) = retained_source(&bucket, state)? {
            return Ok(reusable);
        }
        Ok(historical_coverage(
            &bucket,
            state,
            Range {
                from: self.day,
                to: self.day + DAY,
            },
            self.total.range.to,
            self.boundary.as_ref().map(|input| input.queried_to),
            self.total.projection.period.complete,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cma_types::{SandboxId, SubjectId};

    #[test]
    fn legacy_projection_can_be_replaced_at_the_same_source_revision() {
        let state = SandboxUsage {
            sandbox_id: SandboxId("bucket-fixture".into()),
            owner: SubjectId("owner-fixture".into()),
            name: String::new(),
            status: "active".into(),
            allocation: Allocation::default(),
            created_at: 0,
            tracking_started_at: 0,
            last_observed_at: 0,
            source_seq: 1,
            source_revision: 1,
            revision: 1,
            has_started: true,
            complete_lifecycle: true,
            totals: Default::default(),
        };
        let next = build_covered(&state, &[], Range { from: 0, to: HOUR }, DAY).unwrap();
        let document = next.document().unwrap();
        let stored_projection = document
            .get_document("record")
            .unwrap()
            .get_document("total")
            .unwrap()
            .get_document("projection")
            .unwrap();
        assert!(!stored_projection.contains_key("continuity"));
        assert!(document.contains_key("revision_evidence_record"));
        assert!(DayBucket::read(&document)
            .unwrap()
            .total
            .projection
            .continuity
            .is_some());
        assert_eq!(
            document.get_i32("projection_version").ok(),
            Some(allocation::PROJECTION_VERSION)
        );
        let mut stale = next.clone();
        stale.total.projection.period.complete = false;
        let mut old_document = stale.document().unwrap();
        assert!(stale.may_replace(&next, &old_document, &document).is_err());
        old_document.insert("projection_version", 2_i32);
        let old = DayBucket::read(&old_document).unwrap();
        assert!(old.may_replace(&next, &old_document, &document).unwrap());
        old_document.remove("projection_version");
        let old = DayBucket::read(&old_document).unwrap();
        assert!(old.may_replace(&next, &old_document, &document).unwrap());
    }
}

// Fixed outcomes only: driver errors can include collection filters or identities.
fn unavailable(_: impl std::fmt::Display) -> MetricsError {
    MetricsError::Unavailable
}

fn encode<T: Serialize>(value: &T) -> Result<mongodb::bson::Bson> {
    mongodb::bson::serialize_to_bson(value).map_err(unavailable)
}

fn decode<T: serde::de::DeserializeOwned>(document: &Document) -> Result<T> {
    if document.get_i64("document_schema_version").ok() != Some(1) {
        return Err(MetricsError::Unavailable);
    }
    mongodb::bson::deserialize_from_bson(
        document
            .get("record")
            .cloned()
            .ok_or(MetricsError::Unavailable)?,
    )
    .map_err(unavailable)
}
