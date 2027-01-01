use cma_core_store::retained_provider_readback::settlement_rules::{
    settled_commit, staged_write, SettledCommit, StagedWrite,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, ClientSession};

use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::sandbox_mongo::{commit_transaction, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;

use super::{db_unavailable, domain_error};

impl MongoSandboxStore {
    // formal: blocked — Commit an applied write, resolve an unknown response by exact readback and abort every other staged result. | MongoDB transaction | cma_core_store::retained_provider_readback::settlement_rules::staged_write and cma_core_store::retained_provider_readback::settlement_rules::settled_commit select commit, abort or exact readback on the caller session. | store::sandbox_controls::atomic_pause_revive::command::tests::pause_suspend_replay_qualifies_the_persisted_permit
    pub(super) async fn settle_retained_write<T>(
        &self,
        session: &mut ClientSession,
        staged: Result<Confirmed<T>, ApplyError>,
        replay: impl FnOnce(&T) -> Result<Document, SandboxStoreError>,
    ) -> Result<Confirmed<T>, SandboxStoreError> {
        let value = match staged_write(staged) {
            StagedWrite::Commit(value) => value,
            StagedWrite::Abort(kept) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return kept.map_err(domain_error);
            }
        };
        match settled_commit(commit_transaction(session).await) {
            SettledCommit::Applied => Ok(Confirmed::Applied(value)),
            SettledCommit::ReadBack(error) => {
                self.read_sandbox_operation_commit(session, replay(&value)?, error)
                    .await?;
                Ok(Confirmed::Replayed(value))
            }
            SettledCommit::Unavailable(error) => Err(db_unavailable(error)),
        }
    }
}
