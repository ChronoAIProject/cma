//! Continue an admitted Paused image update after its original-image Revive.
//!
//! Op 7 commits `Active` with the admitted target retained. Op 8 is admitted
//! here in its own transaction, and only a confirmed commit wakes the
//! dispatcher. Every attempt is fenced by the Revive lease and the retained
//! target, so the Revive publisher and the reconciler may both attempt it.

use super::{read_sandbox, signed, ApplyError, MongoSandboxStore};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{commit_transaction, is_transient, CommitOutcome};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxStatus;
use layer2_core::SandboxId;
use mongodb::bson::{doc, Bson};
use mongodb::options::ReadConcern;

/// Bounded retries for transient transaction failures only.
const TRANSIENT_ATTEMPTS: usize = 3;

/// The result of one follow-up continuation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageUpdateFollowup {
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

impl MongoSandboxStore {
    /// Admit Op 8 for the target retained by a published Op 7.
    pub(crate) async fn continue_image_update_followup(
        &self,
        sandbox_id: &SandboxId,
        owner_member: &str,
    ) -> Result<ImageUpdateFollowup, SandboxStoreError> {
        if owner_member.is_empty() {
            return Err(SandboxStoreError::InvalidTransaction(
                "image update follow-up requires an owning member",
            ));
        }
        for _ in 0..TRANSIENT_ATTEMPTS {
            if let Attempt::Done(outcome) = self
                .attempt_image_update_followup(sandbox_id, owner_member)
                .await?
            {
                return Ok(outcome);
            }
        }
        Ok(ImageUpdateFollowup::Deferred)
    }

    async fn attempt_image_update_followup(
        &self,
        sandbox_id: &SandboxId,
        owner_member: &str,
    ) -> Result<Attempt, SandboxStoreError> {
        let Some(row) = self
            .sandboxes
            .find_one(doc! { "_id": sandbox_id.as_str() })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?
        else {
            return Ok(Attempt::Done(ImageUpdateFollowup::NotPending));
        };
        let expected = read_sandbox(&row)?;
        let Some(target_image) = expected
            .pending_followup_update()
            .filter(|_| expected.status == SandboxStatus::Active)
            .map(str::to_owned)
        else {
            return Ok(Attempt::Done(ImageUpdateFollowup::NotPending));
        };
        if expected.has_financial_hold() {
            return Ok(Attempt::Done(ImageUpdateFollowup::Deferred));
        }
        // Admission rechecks this epoch inside the transaction.
        let owner_epoch = match row.get("owner_epoch") {
            Some(Bson::Int32(epoch)) => u64::try_from(*epoch).ok().filter(|epoch| *epoch > 0),
            Some(Bson::Int64(epoch)) => u64::try_from(*epoch).ok().filter(|epoch| *epoch > 0),
            None => Some(1),
            _ => None,
        }
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid retained receiver epoch".into()))?;
        let admitted_at_ms = self
            .sandbox_phases(SandboxStatus::Active.as_str())
            .server_time_ms()
            .await?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => return Ok(Attempt::Retry),
            Err(error) => return Err(unavailable(error)),
        };
        let staged = self
            .stage_image_update_followup(
                scope,
                &expected,
                owner_member,
                owner_epoch,
                admitted_at_ms,
            )
            .await;
        let (transaction, rotating, lease) = match staged {
            Ok(Some(staged)) => staged,
            Ok(None) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return Ok(Attempt::Done(ImageUpdateFollowup::NotPending));
            }
            Err(error) => {
                session.abort_guarded().await.map_err(unavailable)?;
                return match error {
                    ApplyError::Driver(error) if is_transient(&error) => Ok(Attempt::Retry),
                    ApplyError::Driver(error) => Err(unavailable(error)),
                    ApplyError::Domain(
                        reason @ (SandboxStoreError::Conflict
                        | SandboxStoreError::LifecycleBusy { .. }
                        | SandboxStoreError::Budget(_)),
                    ) => {
                        tracing::info!(
                            sandbox_id = %sandbox_id,
                            target_image = %target_image,
                            reason = %reason,
                            "image update follow-up deferred until admitted work settles"
                        );
                        Ok(Attempt::Done(ImageUpdateFollowup::Deferred))
                    }
                    ApplyError::Domain(error) => Err(error),
                };
            }
        };
        match commit_transaction(transaction).await {
            CommitOutcome::Committed => {}
            CommitOutcome::Unknown(error) => {
                let fence = signed(lease.op_fence, "follow-up update fence")
                    .map_err(SandboxStoreError::Corrupt)?;
                self.read_sandbox_operation_commit(
                    transaction,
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
            CommitOutcome::Retry(_) => return Ok(Attempt::Retry),
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
        self.sandbox_admitted.notify_one();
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

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
