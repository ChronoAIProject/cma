use super::aggregate_projections::{GENERATION_FIELD, INVALIDATED_FIELD, MANIFEST_FIELD};
use super::*;
use cma_usage::{report_snapshot, ProjectionManifest};
use layer2_core::sandbox_metrics::Report;
use view_authority::snapshot_error;

impl ReportingStore {
    #[cfg(test)]
    pub(super) async fn projected_generation(&self, report: &Report) -> Result<Option<i64>> {
        Ok(self
            .projected_family(report, "chart_total")
            .await?
            .map(|manifest| manifest.generation))
    }

    pub(super) async fn projected_family(
        &self,
        report: &Report,
        family: &str,
    ) -> Result<Option<ProjectionManifest>> {
        Ok(self
            .projected_manifest(report)
            .await?
            .filter(|manifest| manifest.has_family(family)))
    }

    pub(super) async fn projected_manifest(
        &self,
        report: &Report,
    ) -> Result<Option<ProjectionManifest>> {
        if !self.projections_allowed(report) {
            return Ok(None);
        }
        let job = self.initial_namespace(report).await?;
        let projected = job.get(GENERATION_FIELD);
        let generation = projected
            .map(|_| job.get_i64("generation").map_err(unavailable))
            .transpose()?;
        let Some(generation) = report_snapshot::projection_head(
            projected.map(mongodb::bson::Bson::as_i64),
            generation,
            job.get_document(MANIFEST_FIELD).is_ok(),
            job.contains_key(INVALIDATED_FIELD),
        )
        .map_err(snapshot_error)?
        else {
            return Ok(None);
        };
        if !job.contains_key("kind") {
            // Ordinary reports also need full source membership once
            // independently persisted aggregates can outlive a row.
            self.retained_counts(report, &job).await?;
        }
        let manifest = ProjectionManifest::parse(
            generation,
            job.get_document(MANIFEST_FIELD).map_err(unavailable)?,
        )?;
        Ok(Some(manifest))
    }
}
