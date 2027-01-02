//! Agent Manager circuit checks and caller forwarding for report diagnostics.
use super::{now, ReportingStore, Result};
use layer2_core::sandbox_metrics::{Binding, Infrastructure};

impl ReportingStore {
    // formal: core — Forward the MongoDB operation to the Usage implementation of diagnostic_batch_allowed. | diagnostic_batch_allowed
    pub(crate) async fn diagnostic_bindings(
        &self,
        holder: &str,
        candidates: Vec<Binding>,
    ) -> Result<Vec<Binding>> {
        self.persistence
            .diagnostic_bindings(holder, candidates, || self.check_circuit(now()))
            .await
    }

    // formal: core — Forward the MongoDB operation to the Usage implementation of diagnostic_revision. | diagnostic_revision
    pub(crate) async fn save_infrastructure(
        &self,
        holder: &str,
        value: &Infrastructure,
        revision: u64,
    ) -> Result<()> {
        self.check_circuit(now())?;
        self.persistence
            .save_infrastructure(holder, value, revision)
            .await
    }

    // formal: core — Forward the MongoDB operation to the Usage implementation of infrastructure_read. | infrastructure_read
    pub(crate) async fn infrastructure_at(
        &self,
        session: &mut mongodb::ClientSession,
        revision: u64,
        at: u64,
    ) -> Result<Infrastructure> {
        self.persistence
            .infrastructure_at(session, revision, at)
            .await
    }
}
