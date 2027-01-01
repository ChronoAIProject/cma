//! Commit one staged retained write, or confirm it after an unknown commit.

use super::revive_readback::db_unavailable;
use super::settlement_rules::{settled_commit, staged_write, SettledCommit, StagedWrite};
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use crate::sandbox_transactions::phase_write::store_error;
use crate::sandbox_transactions::ApplyError;
use crate::transaction_terminal::{publication::commit_transaction, GuardedTerminal as _};
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, ClientSession};

/// Settle the transaction of `session`. `replay` names the row that must exist
/// when the server did not answer the commit.
// formal: blocked — Commit an applied write, read an unknown commit back and abort every other result. | MongoDB session and driver error | Decided by retained_provider_readback::settlement_rules::staged_write and retained_provider_readback::settlement_rules::settled_commit. | retained_transition_permit::only_an_applied_write_is_committed
pub async fn settle_retained_write<T>(
    records: &impl OperationCommitReadback,
    session: &mut ClientSession,
    staged: Result<Confirmed<T>, ApplyError>,
    replay: impl FnOnce(&T) -> Result<Document, SandboxStoreError>,
) -> Result<Confirmed<T>, SandboxStoreError> {
    let value = match staged_write(staged) {
        StagedWrite::Commit(value) => value,
        StagedWrite::Abort(kept) => {
            session.abort_guarded().await.map_err(db_unavailable)?;
            return kept.map_err(store_error);
        }
    };
    match settled_commit(commit_transaction(session).await) {
        SettledCommit::Applied => Ok(Confirmed::Applied(value)),
        SettledCommit::ReadBack(error) => {
            let row = replay(&value)?;
            records.read_operation_commit(session, row, error).await?;
            Ok(Confirmed::Replayed(value))
        }
        SettledCommit::Unavailable(error) => Err(db_unavailable(error)),
    }
}
