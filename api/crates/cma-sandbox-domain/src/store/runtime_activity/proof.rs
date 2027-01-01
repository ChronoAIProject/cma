use super::evidence::{
    activity_proof_holds, activity_proof_quiet, activity_snapshot_active, activity_snapshot_valid,
    activity_snapshots_match, ActivitySnapshotView,
};
use super::rows::ActivityVectorRows;
use super::*;

impl RuntimeActivitySourceContext {
    // formal: core — Pass the source's eight named fields and process observations to the qualified source check. | store::runtime_activity::source::valid_activity_source_context
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !valid_activity_source_context(
            self.serving_processes,
            self.replica_mode,
            self.clock_uncertainty_ms,
            &self.coverage,
            &[
                &self.source_id,
                &self.adapter_version,
                &self.policy_id,
                &self.producer_id,
                &self.database_id,
                &self.api_image,
                &self.source_revision,
                &self.process_incarnation,
            ],
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl PartialEq for RuntimeActivitySnapshot {
    // formal: core — Compare the two borrowed observations. | store::runtime_activity::evidence::activity_snapshots_match
    fn eq(&self, other: &Self) -> bool {
        activity_snapshots_match(&self.view(), &other.view())
    }
}

impl RuntimeActivitySnapshot {
    // formal: no decision — Borrow the whole observation.
    fn view(&self) -> ActivitySnapshotView<'_> {
        self.view_with(self.vector.rows())
    }

    // formal: no decision — Borrow what a check of the observation reads.
    fn view_to_check(&self) -> ActivitySnapshotView<'_> {
        self.view_with(self.vector.rows_to_check())
    }

    // formal: no decision — Borrow the source, the times, the storage position and the desktops beside the supplied rows.
    fn view_with<'a>(&'a self, vector: ActivityVectorRows<'a>) -> ActivitySnapshotView<'a> {
        ActivitySnapshotView {
            source: &self.source,
            stamp: RuntimeActivityStamp {
                capture_started_at_ms: self.capture_started_at_ms,
                capture_completed_at_ms: self.capture_completed_at_ms,
                watermark_seconds: self.watermark.seconds,
                watermark_increment: self.watermark.increment,
                storage_incarnation: &self.storage_incarnation,
            },
            desktop: &self.desktop,
            vector,
        }
    }

    // formal: core — Pass the borrowed observation and return the fixed refusal. | store::runtime_activity::evidence::activity_snapshot_valid
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        activity_snapshot_valid(&self.view_to_check())
            .then_some(())
            .ok_or_else(invalid)
    }

    // formal: core — Pass the borrowed observation. | store::runtime_activity::evidence::activity_snapshot_active
    pub fn has_activity(&self) -> bool {
        activity_snapshot_active(&self.view())
    }
}

impl RuntimeActivityProof {
    // formal: no decision — Borrow the source of the last observation.
    pub fn source_context(&self) -> &RuntimeActivitySourceContext {
        &self.final_observation.source
    }

    /// The caller supplies authoritative admission time. This method never
    /// refreshes observations or replaces their original context after drift.
    // formal: core — Pass both borrowed observations and the supplied time, and return the fixed refusal. | store::runtime_activity::evidence::activity_proof_quiet
    pub fn validate_at(&self, at_ms: i64) -> Result<(), SandboxStoreError> {
        activity_proof_quiet(
            self.schema_version,
            &self.initial.view_to_check(),
            &self.final_observation.view_to_check(),
            at_ms,
        )
        .then_some(())
        .ok_or_else(invalid)
    }

    // formal: core — Pass the three borrowed observations and the supplied time, and return the fixed refusal. | store::runtime_activity::evidence::activity_proof_holds
    pub fn compare_current(
        &self,
        current: &RuntimeActivitySnapshot,
        at_ms: i64,
    ) -> Result<(), SandboxStoreError> {
        activity_proof_holds(
            self.schema_version,
            &self.initial.view_to_check(),
            &self.final_observation.view_to_check(),
            &current.view_to_check(),
            at_ms,
        )
        .then_some(())
        .ok_or_else(invalid)
    }
}
