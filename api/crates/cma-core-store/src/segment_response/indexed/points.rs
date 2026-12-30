use super::*;

impl<P: ReadPort> Reader<P> {
    pub(super) async fn source_points(
        &mut self,
        sequences: &[u64],
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.store
            .points(&self.captured, sequences, &mut self.session)
            .await
    }
}
