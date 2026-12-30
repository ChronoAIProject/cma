use super::MongoSandboxStore;
use layer2_core::{sandbox::Sandbox, SandboxId};
use mongodb::ClientSession;

impl MongoSandboxStore {
    pub(in crate::store) async fn legacy_reuse_blocks_quiescence(
        &self,
        current: &Sandbox,
        next: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        self.core()
            .legacy_reuse_blocks_quiescence(current, next, session)
            .await
    }

    pub(in crate::store) async fn pending_legacy_reuse(
        &self,
        id: &SandboxId,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        self.core().pending_legacy_reuse(id, session).await
    }
}
