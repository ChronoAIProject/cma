//! Continue an admitted Paused image update after its original-image Revive.
//!
//! Op 7 commits `Active` with the admitted target retained. Op 8 is admitted
//! here in its own transaction, and only a confirmed commit wakes the
//! dispatcher. Every attempt is fenced by the Revive lease and the retained
//! target, so the Revive publisher and the reconciler may both attempt it.

use super::image_update_followup_rules::{
    followup_aborts, followup_may_attempt, followup_member_named, followup_next,
    followup_owner_epoch, followup_refusal, followup_target, staged_result, FollowupNext,
    FollowupResult, StageFailure, StoredOwnerEpoch,
};
use super::phase_write::store_error;
use super::ApplyError;
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;
use cma_kit_mongo::{signed, transactions::is_transient};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{lifecycle::ActiveOpLease, Sandbox, SandboxStatus};
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

/// The result of one follow-up continuation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImageUpdateFollowup {
    /// No Active Sandbox retains an admitted follow-up target.
    NotPending,
    /// Admitted Agent or Workspace work has not settled, a spend stop is in
    /// force, or another writer moved the Sandbox first. The target stays
    /// recorded on the row and the reconciler continues it later.
    Deferred,
    /// Op 8 committed and the dispatcher was woken.
    Staged,
}

enum Attempt {
    Done(ImageUpdateFollowup),
    Retry,
}

/// The owner, epoch and time of one admission.
#[derive(Debug, Clone, Copy)]
pub struct FollowupAdmission<'a> {
    pub owner_member: &'a str,
    pub owner_epoch: u64,
    pub admitted_at_ms: i64,
}

/// The staged Sandbox and its lease, or nothing when no target is pending.
pub type StagedFollowup = Result<Option<(Sandbox, ActiveOpLease)>, ApplyError>;

/// The caller's decoder, clock, admission step and wake.
pub trait ImageUpdateFollowupStore: OperationCommitReadback {
    fn decode_sandbox(&self, row: &Document) -> Result<Sandbox, SandboxStoreError>;

    /// Read the database clock that times the admission.
    fn server_time_ms(&self) -> BoxFuture<'_, Result<i64, SandboxStoreError>>;

    /// Start the transaction and stage the update in it. The outer error
    /// means that the transaction did not start.
    fn stage_followup<'a>(
        &'a self,
        session: &'a mut ClientSession,
        expected: &'a Sandbox,
        admission: FollowupAdmission<'a>,
    ) -> BoxFuture<'a, mongodb::error::Result<StagedFollowup>>;

    fn wake_admission(&self);
}

impl CoreStore {
    /// Admit Op 8 for the target retained by a published Op 7.
    // formal: blocked — Require an owner, then repeat a transient attempt within its bound. | MongoDB driver and async trait | Decided by sandbox_transactions::image_update_followup_rules::followup_member_named and sandbox_transactions::image_update_followup_rules::followup_may_attempt. | image_update_followup::an_unread_sandbox_is_not_continued
    pub async fn continue_image_update_followup(
        &self,
        records: &impl ImageUpdateFollowupStore,
        sandbox_id: &SandboxId,
        owner_member: &str,
    ) -> Result<ImageUpdateFollowup, SandboxStoreError> {
        if !followup_member_named(owner_member) {
            return Err(SandboxStoreError::InvalidTransaction(
                "image update follow-up requires an owning member",
            ));
        }
        let mut started = 0;
        while followup_may_attempt(started) {
            started += 1;
            if let Attempt::Done(outcome) = self
                .attempt_image_update_followup(records, sandbox_id, owner_member)
                .await?
            {
                return Ok(outcome);
            }
        }
        Ok(ImageUpdateFollowup::Deferred)
    }

    // formal: blocked — Read the retained target, stage its admission and settle the commit. | MongoDB driver, BSON, async trait and Sandbox aggregate | Decided by sandbox_transactions::image_update_followup_rules::followup_target, sandbox_transactions::image_update_followup_rules::followup_owner_epoch, sandbox_transactions::image_update_followup_rules::followup_next and sandbox_transactions::image_update_followup_rules::followup_aborts. | image_update_followup::an_unread_sandbox_is_not_continued
    async fn attempt_image_update_followup(
        &self,
        records: &impl ImageUpdateFollowupStore,
        sandbox_id: &SandboxId,
        owner_member: &str,
    ) -> Result<Attempt, SandboxStoreError> {
        let Some(row) = self
            .sandboxes()
            .find_one(doc! { "_id": sandbox_id.as_str() })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(Attempt::Done(ImageUpdateFollowup::NotPending));
        };
        let expected = records.decode_sandbox(&row)?;
        let Some(target_image) =
            followup_target(expected.status, expected.pending_followup_update()).map(str::to_owned)
        else {
            return Ok(Attempt::Done(ImageUpdateFollowup::NotPending));
        };
        // Admission rechecks this epoch inside the transaction.
        let owner_epoch = followup_owner_epoch(stored_owner_epoch(&row))
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid retained receiver epoch".into()))?;
        let admission = FollowupAdmission {
            owner_member,
            owner_epoch,
            admitted_at_ms: records.server_time_ms().await?,
        };
        let client = self.database().client();
        let mut session = client.start_session().await.map_err(unavailable)?;
        let (result, staged) = observe_staged(
            records
                .stage_followup(&mut session, &expected, admission)
                .await,
        );
        if followup_aborts(result) {
            session.abort_guarded().await.map_err(unavailable)?;
        }
        let (rotating, lease) = match (followup_next(result), staged) {
            (FollowupNext::Commit, Ok(Some(staged))) => staged,
            (FollowupNext::Retry, _) => return Ok(Attempt::Retry),
            (FollowupNext::Defer, Err(reason)) => {
                tracing::info!(
                    sandbox_id = %sandbox_id,
                    target_image = %target_image,
                    reason = %reason,
                    "image update follow-up deferred until admitted work settles"
                );
                return Ok(Attempt::Done(ImageUpdateFollowup::Deferred));
            }
            (_, Err(error)) => return Err(error),
            (_, Ok(_)) => return Ok(Attempt::Done(ImageUpdateFollowup::NotPending)),
        };
        let (result, error) = match commit_transaction(&mut session).await {
            CommitOutcome::Committed => (FollowupResult::Committed, None),
            CommitOutcome::Unknown(error) => (FollowupResult::CommitUnknown, Some(error)),
            CommitOutcome::Retry(error) => (FollowupResult::CommitAborted, Some(error)),
            CommitOutcome::Failed(error) => (FollowupResult::CommitUnresolved, Some(error)),
        };
        match (followup_next(result), error) {
            (FollowupNext::Complete, _) => {}
            (FollowupNext::Confirm, Some(error)) => {
                let fence = signed(lease.op_fence, "follow-up update fence")
                    .map_err(SandboxStoreError::Corrupt)?;
                records
                    .read_operation_commit(
                        &session,
                        doc! {
                            "_id": sandbox_id.as_str(),
                            "status": SandboxStatus::Rotating.as_str(),
                            "op_lease.op_id": &lease.op_id,
                            "op_lease.op_fence": fence,
                        },
                        error,
                    )
                    .await?;
            }
            (FollowupNext::Retry, _) => return Ok(Attempt::Retry),
            (_, Some(error)) => return Err(unavailable(error)),
            (_, None) => return Err(SandboxStoreError::Conflict),
        }
        records.wake_admission();
        tracing::info!(
            sandbox_id = %sandbox_id,
            operation_id = %lease.op_id,
            fence = lease.op_fence,
            target_image = %target_image,
            rollback_image = rotating.lifecycle.rollback_image.as_deref().unwrap_or_default(),
            "image update follow-up admitted after the original-image Revive"
        );
        Ok(Attempt::Done(ImageUpdateFollowup::Staged))
    }
}

/// Observe the stored receiver epoch. A BSON null is a value of another type.
// formal: blocked — Observe the driver's BSON variant and keep its full signed value. | BSON | The observed variant is judged by sandbox_transactions::image_update_followup_rules::followup_owner_epoch. | image_update_followup::a_stored_epoch_keeps_its_type_and_sign
pub fn stored_owner_epoch(row: &Document) -> StoredOwnerEpoch {
    match row.get("owner_epoch") {
        None => StoredOwnerEpoch::Missing,
        Some(Bson::Int32(epoch)) => StoredOwnerEpoch::Signed(i64::from(*epoch)),
        Some(Bson::Int64(epoch)) => StoredOwnerEpoch::Signed(*epoch),
        Some(_) => StoredOwnerEpoch::Other,
    }
}

/// Name the result of one staged admission and keep its original error.
#[allow(clippy::type_complexity)]
// formal: blocked — Name the result from the driver's transient label and the class of the refusal. | MongoDB driver error and SandboxStoreError | Decided by sandbox_transactions::image_update_followup_rules::staged_result and sandbox_transactions::image_update_followup_rules::followup_refusal. | image_update_followup::a_staged_result_keeps_its_original_error
pub fn observe_staged(
    staged: mongodb::error::Result<StagedFollowup>,
) -> (
    FollowupResult,
    Result<Option<(Sandbox, ActiveOpLease)>, SandboxStoreError>,
) {
    let result = staged_result(
        staged
            .as_ref()
            .map(|staged| staged.as_ref().map(Option::as_ref).map_err(stage_failure)),
        |error: &mongodb::error::Error| is_transient(error),
    );
    let kept = match staged {
        Ok(staged) => staged.map_err(store_error),
        Err(error) => Err(unavailable(error)),
    };
    (result, kept)
}

// formal: core — Name the class of the refusal or borrow the error of the driver. | sandbox_transactions::image_update_followup_rules::followup_refusal
fn stage_failure(error: &ApplyError) -> StageFailure<&mongodb::error::Error> {
    match error {
        ApplyError::Driver(error) => StageFailure::Driver(error),
        ApplyError::Domain(error) => StageFailure::Refused(followup_refusal(
            matches!(error, SandboxStoreError::Conflict),
            matches!(error, SandboxStoreError::LifecycleBusy { .. }),
            matches!(error, SandboxStoreError::Budget(_)),
        )),
    }
}

// formal: no decision — Keep the driver's error text.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
