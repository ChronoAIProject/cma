use super::*;

impl<P: ReadPort> Reader<P> {
    // formal: no decision — Read the requested sequences from the captured certified log on its own session.
    pub(super) async fn source_points(
        &mut self,
        sequences: &[u64],
    ) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
        self.store
            .points(&self.captured, sequences, &mut self.session)
            .await
    }
}
