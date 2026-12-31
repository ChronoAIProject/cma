use super::{snapshot, *};
use crate::{
    report_snapshot::{self, snapshot_error},
    sandbox_metrics::Report,
    ReportingStore,
};

impl ReportingStore {
    // formal: core — MongoDB async manifest lookup uses the proved head fence before inspecting its families. | crate::report_snapshot::projection_head
    pub async fn projected_family(
        &self,
        report: &Report,
        family: &str,
        projections_allowed: bool,
    ) -> Result<Option<ProjectionManifest>> {
        Ok(self
            .projected_manifest(report, projections_allowed)
            .await?
            .filter(|manifest| manifest.has_family(family)))
    }

    // formal: core — MongoDB BSON supplies the copied fields for the proved projection head decision. | crate::report_snapshot::projection_head
    pub async fn projected_manifest(
        &self,
        report: &Report,
        projections_allowed: bool,
    ) -> Result<Option<ProjectionManifest>> {
        if !projections_allowed {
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
        if report_snapshot::projection_membership_required(snapshot::kind(&job)) {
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
