use super::workspace_prepare_observations::{
    WorkspacePrepareObservation, WorkspacePrepareObservations,
};
use super::Workspace;

impl Workspace {
    pub fn record_prepare_observation(
        &mut self,
        sample: WorkspacePrepareObservation,
        terminal: bool,
    ) {
        if !self.is_initial_preparation() {
            return;
        }
        let Ok(request) = self.original_prepare_request() else {
            return;
        };
        WorkspacePrepareObservations::record(
            &mut self.work.prepare_observations,
            request.operation_id,
            request.request_sha256,
            sample,
            terminal,
        );
    }
}
