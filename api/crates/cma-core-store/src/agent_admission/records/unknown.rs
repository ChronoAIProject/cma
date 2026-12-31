//! Answer an admission whose commit is unknown, without admitting it again.
use layer2_core::sandbox::store::{
    AgentAdmission, AgentAdmissionResult, AgentCreation, SandboxStoreError,
};
use mongodb::{bson::Timestamp, ClientSession};
use std::future::Future;

use super::{
    load_error, load_replay, replay_at_snapshot,
    rules::{admission_readback, ReadbackAnswer, ReadbackFact},
    AdmissionRecords, ReusedReceipt,
};
use crate::{
    agent_admission_replay_source::ReplayRead,
    agent_log_segments::{log_store::SegmentLogStore, writer_commit::Recorded},
    lifecycle_transaction::readback_rules::commit_readback_time,
};

/// The publication that recorded a reuse, read back in one snapshot.
pub trait ReusePublication: Send + Sync {
    fn stands<S: SegmentLogStore>(
        &self,
        store: &S,
        session: &mut ClientSession,
    ) -> impl Future<Output = Result<bool, SandboxStoreError>> + Send;
}

impl ReusePublication for Recorded {
    // formal: no decision — Ask the recorded publication itself.
    async fn stands<S: SegmentLogStore>(
        &self,
        store: &S,
        session: &mut ClientSession,
    ) -> Result<bool, SandboxStoreError> {
        self.matches(store, session).await
    }
}

/// Read an existing Agent back at the time of its unknown commit. The caller bounds the wait.
/// Corrupt proof is refused without a quarantine, and no other Agent is selected.
// formal: core — Confirm an existing Agent only when the replay at the commit time is exactly the admitted creation. | MongoDB snapshot session and typed equality | Refuse a missing time before any read, then replay with the read-only policy and hand over the comparison. Also decided by lifecycle_transaction::readback_rules::commit_readback_time. | agent_admission::records::rules::admission_readback
pub fn existing_admission_reader<S: AdmissionRecords + Send + 'static>(
    store: S,
    admission: AgentAdmission,
    expected: AgentCreation,
    at: Option<Timestamp>,
) -> Result<
    impl Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + Send + 'static,
    SandboxStoreError,
> {
    let at = commit_readback_time(at).map_err(|_| unresolved(EXISTING))?;
    Ok(async move {
        let mut session = snapshot_at(&store, at, EXISTING).await?;
        let read = ReplayRead::UncertainSnapshot;
        let replay = Box::pin(load_replay(&store, &admission, &mut session, read))
            .await
            .map_err(load_error)?
            .map(|receipt| receipt.result());
        // The original key, request, Agent, time, first prompt and revision must all be equal.
        let fact = match &replay {
            Some(replay) => ReadbackFact::Existing {
                same: replay.creation() == &expected,
            },
            None => ReadbackFact::Missing,
        };
        answer(admission_readback(fact), expected, EXISTING)
    })
}

/// Read a reuse back at the time of its unknown commit. The caller bounds the wait.
// formal: core — Confirm a reuse only when its publication stands and the replay names the same Agent, Worktree and first entry. | MongoDB snapshot session and typed equality | Refuse a missing time before any read, prove the publication, then replay in the same snapshot and hand over each value. Also decided by lifecycle_transaction::readback_rules::commit_readback_time. | agent_admission::records::rules::admission_readback
pub fn reused_admission_reader<S, P>(
    store: S,
    admission: AgentAdmission,
    receipt: Box<ReusedReceipt<P>>,
    at: Option<Timestamp>,
) -> Result<
    impl Future<Output = Result<AgentAdmissionResult, SandboxStoreError>> + Send + 'static,
    SandboxStoreError,
>
where
    S: AdmissionRecords + Send + 'static,
    P: ReusePublication + 'static,
{
    let at = commit_readback_time(at).map_err(|_| unresolved(REUSED))?;
    Ok(async move {
        let mut session = snapshot_at(&store, at, REUSED).await?;
        let recorded = receipt.recorded.stands(&store, &mut session).await?;
        let replay = if recorded {
            replay_at_snapshot(&store, &admission, &mut session).await?
        } else {
            None
        };
        let fact = match &replay {
            Some(replay) => {
                let (found, selected) = (replay.creation(), &receipt.creation);
                ReadbackFact::Reused {
                    recorded,
                    agent: (found.agent.id.as_str(), selected.agent.id.as_str()),
                    worktree: (found.worktree.id.as_str(), selected.worktree.id.as_str()),
                    same_entry: found.initial_log == selected.initial_log,
                }
            }
            None => ReadbackFact::Missing,
        };
        answer(admission_readback(fact), receipt.creation, REUSED)
    })
}

const EXISTING: &str =
    "existing Agent admission outcome remains unknown; retain the original admission";
const REUSED: &str =
    "Agent reuse publication outcome remains unknown; retain the original admission";

// formal: blocked — Open the snapshot of the unknown commit. | MongoDB driver session | The session reads at exactly the supplied time, and without a session the outcome stays unknown. | admission_records::an_existing_agent_is_confirmed_only_exactly
async fn snapshot_at<S: AdmissionRecords>(
    store: &S,
    at: Timestamp,
    unknown: &str,
) -> Result<ClientSession, SandboxStoreError> {
    store
        .client()
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(|_| unresolved(unknown))
}

// formal: blocked — Report the confirmed Agent, a conflict or the unknown outcome. | Layer 2 store error | Each of the three answers keeps its category. | admission_records::an_existing_agent_is_confirmed_only_exactly
fn answer(
    answer: ReadbackAnswer,
    creation: AgentCreation,
    unknown: &str,
) -> Result<AgentAdmissionResult, SandboxStoreError> {
    match answer {
        ReadbackAnswer::Confirmed => Ok(AgentAdmissionResult::Existing(creation)),
        ReadbackAnswer::Other => Err(SandboxStoreError::Conflict),
        ReadbackAnswer::Unresolved => Err(unresolved(unknown)),
    }
}

// formal: blocked — Report an unknown outcome with its fixed text. | String conversion | The category is unavailable, and both texts are the original ones. | admission_records::an_existing_agent_is_confirmed_only_exactly
fn unresolved(unknown: &str) -> SandboxStoreError {
    SandboxStoreError::Unavailable(unknown.into())
}
