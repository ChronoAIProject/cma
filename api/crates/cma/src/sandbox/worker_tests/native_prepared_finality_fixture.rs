//! Deterministic provider observations for a prepared Create's original
//! Claim: hold it alive, answer for another authority, or prove it gone.
use layer3_adapter::agent_sandbox::{NativePoolCleanup, NativePoolMember};
use layer3_adapter::create_allocation::{
    CreateAllocationFinality, CreateAllocationRollback, PreparedClaimRollbackJournal,
};
use std::sync::Mutex;
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::sandbox::worker_tests) enum PreparedFinality {
    /// The exact Claim stays alive: no checkpoint, no finality.
    #[default]
    Withheld,
    /// A finality answer for a different write fence.
    Mismatched,
    /// The exact write fence with a same-name replacement in the returned inventory.
    ReplacedMember,
    /// Compute finality matches the original member but the stored PVC identity changes.
    ReplacedCheckpoint,
    /// Record the exact checkpoint and wait while the admitted preparation changes.
    RecheckPreparation,
    /// Checkpoint the exact Claim and member, then prove compute gone.
    Final,
}

/// One provider request: the mode that answered it, the exact request and
/// admitted member, and whether any finality returned matches that request.
#[derive(Clone, Debug)]
pub(in crate::sandbox::worker_tests) struct PreparedRequest {
    pub(in crate::sandbox::worker_tests) mode: PreparedFinality,
    pub(in crate::sandbox::worker_tests) rollback: CreateAllocationRollback,
    pub(in crate::sandbox::worker_tests) member: NativePoolMember,
    pub(in crate::sandbox::worker_tests) answered_matching: Option<bool>,
}

#[derive(Default)]
pub(in crate::sandbox::worker_tests) struct PreparedClaimFixture {
    pub(in crate::sandbox::worker_tests) mode: Mutex<PreparedFinality>,
    /// Every provider request, to prove the exact claimed runtime was targeted.
    pub(in crate::sandbox::worker_tests) requests: Mutex<Vec<PreparedRequest>>,
    reply_gate: Mutex<Option<FinalityGate>>,
}

struct FinalityGate {
    checkpointed: oneshot::Sender<NativePoolCleanup>,
    release: oneshot::Receiver<()>,
}

impl PreparedClaimFixture {
    pub(in crate::sandbox::worker_tests) fn set(&self, mode: PreparedFinality) {
        *self.mode.lock().unwrap() = mode;
    }

    pub(in crate::sandbox::worker_tests) fn requests(&self) -> Vec<PreparedRequest> {
        self.requests.lock().unwrap().clone()
    }

    pub(in crate::sandbox::worker_tests) fn hold_preparation_recheck(
        &self,
    ) -> (oneshot::Receiver<NativePoolCleanup>, oneshot::Sender<()>) {
        let (checkpointed, checkpointed_rx) = oneshot::channel();
        let (release_tx, release) = oneshot::channel();
        assert!(
            self.reply_gate
                .lock()
                .unwrap()
                .replace(FinalityGate {
                    checkpointed,
                    release,
                })
                .is_none()
        );
        self.set(PreparedFinality::RecheckPreparation);
        (checkpointed_rx, release_tx)
    }

    pub(super) async fn finalize(
        &self,
        rollback: &CreateAllocationRollback,
        member: &NativePoolMember,
        journal: &dyn PreparedClaimRollbackJournal,
    ) -> layer3_adapter::Result<Option<CreateAllocationFinality>> {
        let mode = *self.mode.lock().unwrap();
        let answer = self.answer(mode, rollback, member, journal).await;
        self.requests.lock().unwrap().push(PreparedRequest {
            mode,
            rollback: rollback.clone(),
            member: member.clone(),
            answered_matching: answer
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .map(|finality| finality.matches(rollback)),
        });
        answer
    }

    async fn answer(
        &self,
        mode: PreparedFinality,
        rollback: &CreateAllocationRollback,
        member: &NativePoolMember,
        journal: &dyn PreparedClaimRollbackJournal,
    ) -> layer3_adapter::Result<Option<CreateAllocationFinality>> {
        let target = rollback.native_claim.as_deref().unwrap();
        let mut checkpoint = NativePoolCleanup {
            request: target.request.clone(),
            claim: target.recorded.clone(),
            members: vec![member.clone()],
        };
        match mode {
            PreparedFinality::Withheld => Ok(None),
            PreparedFinality::Mismatched => {
                let mut other = rollback.clone();
                other.action_key.push_str("-other");
                assert!(matches!(
                    journal.prepared_cleanup(&other).await,
                    Err(layer3_adapter::AdapterError::Unavailable(_))
                ));
                let mut other = rollback.clone();
                other.allocation.originating_fence += 1;
                assert!(matches!(
                    journal
                        .checkpoint_prepared_cleanup(&other, None, &checkpoint)
                        .await,
                    Err(layer3_adapter::AdapterError::Unavailable(_))
                ));
                let mut other = rollback.clone();
                other.write_fence += 1;
                Ok(Some(CreateAllocationFinality::fixture_claim_absent(
                    other, checkpoint,
                )))
            }
            PreparedFinality::ReplacedMember => {
                checkpoint.members[0].uid.push_str("-other");
                let prior = journal.prepared_cleanup(rollback).await?;
                if prior.as_ref() != Some(&checkpoint) {
                    journal
                        .checkpoint_prepared_cleanup(rollback, prior.as_ref(), &checkpoint)
                        .await?;
                }
                Ok(Some(CreateAllocationFinality::fixture_claim_absent(
                    rollback.clone(),
                    checkpoint,
                )))
            }
            PreparedFinality::ReplacedCheckpoint => {
                let mut replacement = checkpoint.clone();
                replacement.members[0].pvc_uid = Some("replacement-pvc".to_owned());
                let prior = journal.prepared_cleanup(rollback).await?;
                journal
                    .checkpoint_prepared_cleanup(rollback, prior.as_ref(), &replacement)
                    .await?;
                Ok(Some(CreateAllocationFinality::fixture_claim_absent(
                    rollback.clone(),
                    checkpoint,
                )))
            }
            PreparedFinality::RecheckPreparation => {
                let gate = self.reply_gate.lock().unwrap().take().unwrap();
                let prior = journal.prepared_cleanup(rollback).await?;
                journal
                    .checkpoint_prepared_cleanup(rollback, prior.as_ref(), &checkpoint)
                    .await?;
                gate.checkpointed.send(checkpoint.clone()).unwrap();
                gate.release.await.unwrap();
                Ok(Some(CreateAllocationFinality::fixture_claim_absent(
                    rollback.clone(),
                    checkpoint,
                )))
            }
            PreparedFinality::Final => {
                let prior = journal.prepared_cleanup(rollback).await?;
                if prior.as_ref() != Some(&checkpoint) {
                    journal
                        .checkpoint_prepared_cleanup(rollback, prior.as_ref(), &checkpoint)
                        .await?;
                    return Ok(None);
                }
                // Compute is gone; custody is reconfirmed after the final read.
                if journal.prepared_cleanup(rollback).await?.as_ref() != Some(&checkpoint) {
                    return Ok(None);
                }
                Ok(Some(CreateAllocationFinality::fixture_claim_absent(
                    rollback.clone(),
                    checkpoint,
                )))
            }
        }
    }
}
