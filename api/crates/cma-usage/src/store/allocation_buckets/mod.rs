//! Disposable daily and hourly projections over the allocated ledger.
mod boundary;
mod materialize;
mod reads;
mod schema;
mod summary;

use super::usage_reports::expires;
use crate::allocation_bucket_publication::{
    allocation_bucket_key, boundary_replacement, check_bucket_schema_version,
    check_publication_digests, is_current_projection, plan_publication, PublicationDigestCheck,
    PublicationDigests, PublicationPlan, PublicationRow, StoredProjectionVersion,
};
use crate::{
    sandbox_metrics::{allocation, MetricsError, Range, Result},
    sandbox_usage::{Allocation, SandboxUsage},
};
pub use materialize::build_covered;
use mongodb::bson::{doc, Bson, Document};
pub use reads::read_bucket_page;
use serde::{Deserialize, Serialize};

pub use crate::allocation_bucket_schema_plan::COLLECTION;
pub const DAY: u64 = 86_400;
pub const HOUR: u64 = 3600;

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

    // formal: no decision — Report the presence of the exact retained boundary.
    pub fn has_boundary(&self) -> bool {
        self.boundary.is_some()
    }

    // formal: core — Render the original Sandbox identity and UTC day through the exact key rule. | allocation_bucket_publication::allocation_bucket_key
    pub fn key(&self) -> String {
        allocation_bucket_key(&self.sandbox_id, self.day)
    }

    /// Check whether publication may replace this bucket under its worker fence.
    // formal: core — Compare both actual digest fields under the original version and publication gates. | allocation_bucket_publication::check_publication_digests
    pub fn may_replace(
        &self,
        bucket: &Self,
        existing: &Document,
        document: &Document,
    ) -> Result<bool> {
        let version = match existing.get("projection_version") {
            None => StoredProjectionVersion::Missing,
            Some(mongodb::bson::Bson::Int32(version)) => StoredProjectionVersion::Int32(*version),
            Some(_) => StoredProjectionVersion::Other,
        };
        let plan = plan_publication(&self.publication_row(), &bucket.publication_row())?;
        match plan {
            PublicationPlan::Keep => return Ok(false),
            PublicationPlan::Replace => return Ok(true),
            PublicationPlan::SameRevision { .. } => {}
        }

        let previous = match (
            existing.get("content_sha256"),
            existing.get("revision_evidence_sha256"),
        ) {
            (
                content @ (None | Some(Bson::String(_))),
                evidence @ (None | Some(Bson::String(_))),
            ) => Some(PublicationDigests {
                content: content.and_then(Bson::as_str),
                revision_evidence: evidence.and_then(Bson::as_str),
            }),
            _ => None,
        };
        let incoming = match (
            document.get("content_sha256"),
            document.get("revision_evidence_sha256"),
        ) {
            (
                content @ (None | Some(Bson::String(_))),
                evidence @ (None | Some(Bson::String(_))),
            ) => Some(PublicationDigests {
                content: content.and_then(Bson::as_str),
                revision_evidence: evidence.and_then(Bson::as_str),
            }),
            _ => None,
        };
        match check_publication_digests(version, &plan, previous, incoming) {
            PublicationDigestCheck::Allow => {}
            PublicationDigestCheck::Refuse => return Err(MetricsError::Unavailable),
            PublicationDigestCheck::CompareBson => {
                // Standalone callers can supply non-string BSON values.
                if existing.get("content_sha256") != document.get("content_sha256")
                    || existing.get("revision_evidence_sha256")
                        != document.get("revision_evidence_sha256")
                {
                    return Err(MetricsError::Unavailable);
                }
            }
        }
        if is_current_projection(version) {
            boundary_replacement(
                self.boundary
                    .as_ref()
                    .map(boundary::Boundary::publication_input),
                bucket
                    .boundary
                    .as_ref()
                    .map(boundary::Boundary::publication_input),
            )?;
        }
        Ok(true)
    }

    // formal: no decision — Supply the exact retained or observed bucket fields to the publication rule.
    fn publication_row(&self) -> PublicationRow<'_> {
        PublicationRow {
            owner: &self.owner,
            created_at: self.created_at,
            tracking_started_at: self.tracking_started_at,
            revision: self.revision,
            observed_at: self.last_observed_at,
            source_seq: self.source_seq,
            source_revision: self.source_revision,
            lifecycle_complete: self.complete_lifecycle,
            allocation: &self.allocation,
            coverage: self.total.range,
        }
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
// formal: no decision — Return the fixed bucket storage error without formatting the underlying failure.
pub fn unavailable(_: impl std::fmt::Display) -> MetricsError {
    MetricsError::Unavailable
}

// formal: core — Validate the actual BSON schema version before decoding its record. | allocation_bucket_publication::check_bucket_schema_version
fn decode<T: serde::de::DeserializeOwned>(document: &Document) -> Result<T> {
    check_bucket_schema_version(document.get_i64("document_schema_version").ok())?;
    mongodb::bson::deserialize_from_bson(
        document
            .get("record")
            .cloned()
            .ok_or(MetricsError::Unavailable)?,
    )
    .map_err(unavailable)
}
