use cma_core_store::retained_provider_readback::settlement_rules::{
    retained_permit_commit_matches, settled_commit, staged_write, SettledCommit, StagedWrite,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{Bson, Document},
    ClientSession,
};

use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::sandbox_mongo::{commit_transaction, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;

use super::{db_unavailable, domain_error};

pub(super) struct PermitCommitEvidence<'a> {
    pub field: &'static str,
    pub permit: Bson,
    pub stop: Option<(&'static str, &'a Bson)>,
}

// formal: blocked — Compare the staged permit and any required stop with the actual BSON fields. | BSON equality | Compare whole values from the returned row and pass the results to retained_permit_commit_matches. Dispatch supplies no permit evidence. | store::sandbox_controls::atomic_pause_revive::permits::tests::workspace_stop_readback_requires_exact_values
pub(super) fn permit_readback_confirms(
    evidence: Option<&PermitCommitEvidence<'_>>,
    row: &Document,
) -> bool {
    let compared = evidence.map(|evidence| {
        let permit_matches = row.get(evidence.field) == Some(&evidence.permit);
        let required_stop_matches = evidence
            .stop
            .map(|(field, expected)| row.get(field) == Some(expected));
        (permit_matches, required_stop_matches)
    });
    retained_permit_commit_matches(compared)
}

impl MongoSandboxStore {
    // formal: blocked — Commit an applied write, resolve an unknown response by exact readback and abort every other staged result. | MongoDB transaction | staged_write and settled_commit select the effect. retained_permit_commit_matches qualifies the returned BSON when a permit was staged. | store::sandbox_controls::atomic_pause_revive::permits::tests::workspace_stop_readback_requires_exact_values
    pub(super) async fn settle_retained_write<'a, T>(
        &self,
        session: &mut ClientSession,
        staged: Result<Confirmed<T>, ApplyError>,
        replay: impl FnOnce(&T) -> Result<(Document, Option<PermitCommitEvidence<'a>>), SandboxStoreError>,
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
                let (predicate, evidence) = replay(&value)?;
                let row = self
                    .read_sandbox_operation_commit(session, predicate, error.clone())
                    .await?;
                if permit_readback_confirms(evidence.as_ref(), &row) {
                    Ok(Confirmed::Replayed(value))
                } else {
                    Err(db_unavailable(error))
                }
            }
            SettledCommit::Unavailable(error) => Err(db_unavailable(error)),
        }
    }
}
