use super::*;
use crate::allocation_bucket_coverage::validate_boundary_binding;
use crate::allocation_bucket_publication::{
    advance_expectation, check_hour_count, check_hour_slot, expectation_start, finish_expectations,
    finite_nonnegative_amount, validate_stored_integer, validate_summary_length,
    validate_summary_metadata, validate_summary_period, SummaryMetadata,
};
use crate::completeness_delivery::first_difference;
use sha2::{Digest, Sha256};

impl DayBucket {
    // formal: core — Encode the validated bucket and apply its original payload cap before building the BSON envelope. | allocation_bucket_publication::validate_summary_length
    pub fn document(&self) -> Result<Document> {
        self.validate()?;
        let record = mongodb::bson::serialize_to_bson(self).map_err(unavailable)?;
        let canonical = mongodb::bson::serialize_to_vec(self).map_err(unavailable)?;
        validate_summary_length(canonical.len(), false)?;
        let mut document = doc! {
            "_id": self.key(), "document_schema_version": 1_i64,
            "projection_version": allocation::PROJECTION_VERSION,
            "sandbox_id": &self.sandbox_id, "owner": &self.owner,
            "day": self.day as i64, "revision": self.revision as i64,
            "cutoff": self.total.range.to as i64,
            "content_sha256": format!("{:x}", Sha256::digest(canonical)),
            "expires_at": expires(self.day + 32 * DAY), "record": record,
        };
        document.extend(self.summary_document()?);
        if let Some(boundary) = &self.boundary {
            document.extend(boundary.document(self, &document)?);
        }
        Ok(document)
    }

    // formal: core — Compare the original BSON values to the re-encoded envelope before attaching separate evidence. | completeness_delivery::first_difference
    pub fn read(document: &Document) -> Result<Self> {
        let mut bucket: Self = decode(document)?;
        let expected = bucket.document()?;
        for field in ["_id", "sandbox_id", "owner"] {
            validate_boundary_binding(
                document.get_str(field).map_err(unavailable)?,
                expected.get_str(field).map_err(unavailable)?,
            )?;
        }
        for field in ["day", "revision", "cutoff"] {
            validate_stored_integer(
                document.get_i64(field).ok(),
                expected.get_i64(field).map_err(unavailable)?,
            )?;
        }
        validate_boundary_binding(
            document.get_str("content_sha256").map_err(unavailable)?,
            expected.get_str("content_sha256").map_err(unavailable)?,
        )?;
        let actual = document
            .get_binary_generic("summary_record")
            .map_err(unavailable)?;
        let canonical = expected
            .get_binary_generic("summary_record")
            .map_err(unavailable)?;
        if first_difference(actual, canonical).is_some() {
            return Err(MetricsError::Unavailable);
        }
        validate_boundary_binding(
            document.get_str("summary_sha256").map_err(unavailable)?,
            expected.get_str("summary_sha256").map_err(unavailable)?,
        )?;
        bucket.attach_revision_evidence(document)?;
        bucket.boundary = boundary::Boundary::read(document, &bucket)?;
        Ok(bucket)
    }

    // formal: core — Check the number and original coordinates of every hourly slice before validating its values. | allocation_bucket_publication::check_hour_slot
    pub(super) fn validate(&self) -> Result<()> {
        self.validate_summary_fields()?;
        check_hour_count(self.total.range, self.hours.len())?;
        for (index, hour) in self.hours.iter().enumerate() {
            check_hour_slot(self.day, self.total.range, hour.range, index)?;
            self.validate_slice(hour)?;
        }
        Ok(())
    }

    // formal: core — Validate the original source and UTC coverage fields before evaluating the captured summary. | allocation_bucket_publication::validate_summary_metadata
    pub(super) fn validate_summary_fields(&self) -> Result<()> {
        validate_summary_metadata(&SummaryMetadata {
            version: self.version,
            day: self.day,
            revision: self.revision,
            coverage: self.total.range,
            sandbox_id: &self.sandbox_id,
            owner: &self.owner,
            created_at: self.created_at,
            tracking_started_at: self.tracking_started_at,
            observed_at: self.last_observed_at,
        })?;
        self.validate_slice(&self.total)
    }

    // formal: core — Apply the amount checks and advance through the original expectation intervals. | allocation_bucket_publication::advance_expectation
    fn validate_slice(&self, slice: &Slice) -> Result<()> {
        let p = &slice.projection.period;
        if [
            p.uptime_seconds,
            p.disk_retained_seconds,
            p.cpu_core_hours,
            p.memory_gib_hours,
            p.disk_gib_hours,
        ]
        .iter()
        .any(|v| !finite_nonnegative_amount(v.to_bits()))
        {
            return Err(MetricsError::Unavailable);
        }
        validate_summary_period(
            slice.range,
            p.unknown_seconds,
            p.projected_tail_seconds,
            p.complete,
        )?;
        let mut end = expectation_start(slice.range, self.created_at);
        for expectation in &slice.projection.expectations {
            end = advance_expectation(
                end,
                slice.range.to,
                Range {
                    from: expectation.from,
                    to: expectation.to,
                },
            )?;
        }
        finish_expectations(end, slice.range.to)
    }
}
