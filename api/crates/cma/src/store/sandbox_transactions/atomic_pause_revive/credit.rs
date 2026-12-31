use cma_core_store::credit_standing::owner_pause::{
    credit_pause_agent_ready, credit_pause_cohort, CreditPauseAgentBirth, CreditPauseCohort,
    CreditPauseCohortMember, OwnerPauseCause,
};
use cma_core_store::credit_standing::{CreditStopAction, CreditStopTarget};
use layer2_core::sandbox::lifecycle::{AdmissionRequest, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    Agent, AgentOperationRecord, FirstMessageDelivery, Sandbox, SandboxEventKind, SandboxStatus,
};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::doc;

use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::credit_stop::{
    matches_active_target, CreditInterruptReceipt, CreditPauseAuthority, CreditPauseProgress,
};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, CommitOutcome, MongoSandboxStore,
};
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};

use super::super::transaction::validate_retained_admission;
use super::admission::PauseCohortStage;
use super::command::{retained_command_epoch, LifecycleCommandReceipt};
use super::{
    conflict, corrupt, db_unavailable, domain_error, ApplyError, RetainedPause, RetainedPauseCause,
};

pub(in crate::store) struct GuardedCreditPause<'a> {
    pub(super) target: &'a CreditStopTarget,
    pub(super) authority: CreditPauseAuthority<'a>,
    pub(super) settled: &'a [CreditInterruptReceipt],
}

enum CreditPauseStage {
    NoWrite(CreditPauseProgress),
    Staged(LifecycleCommandReceipt),
}

impl MongoSandboxStore {
    // formal: blocked — Commit a credit-owned retained Pause and confirm its exact receipt on an uncertain commit. | MongoDB driver | Reuse the retained lifecycle transaction receipt and readback. | credit_pause_requires_current_standing_and_replays_exact_target
    pub(crate) async fn admit_owner_credit_pause(
        &self,
        target: &CreditStopTarget,
        authority: CreditPauseAuthority<'_>,
        settled: &[CreditInterruptReceipt],
    ) -> Result<CreditPauseProgress, SandboxStoreError> {
        use CreditPauseProgress::{Admitted, PendingDrain, TargetChanged};

        if target.action != CreditStopAction::Pause {
            return Ok(TargetChanged);
        }
        let member = self.sandbox_admission_member(&target.sandbox)?;
        let (mut session, permit) = self
            .open_admitted_session(Some(&member), store_deadline(), "credit_pause")
            .await
            .map_err(AdmittedOpenError::into_conflict)?;
        let (progress, uncertain) = with_member_permit(permit, async {
            let scope = TransactionScope::start(&mut session)
                .await
                .map_err(db_unavailable)?;
            let staged = self
                .stage_owner_credit_pause(
                    scope,
                    GuardedCreditPause {
                        target,
                        authority,
                        settled,
                    },
                    &member,
                )
                .await;
            let receipt = match staged {
                Ok(CreditPauseStage::NoWrite(progress)) => {
                    session.abort_guarded().await.map_err(db_unavailable)?;
                    return Ok((progress, None));
                }
                Ok(CreditPauseStage::Staged(receipt)) => receipt,
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return match error {
                        ApplyError::Domain(SandboxStoreError::Conflict) => Ok((PendingDrain, None)),
                        ApplyError::Driver(error) if is_confirmed_body_retry(&error) => {
                            Ok((PendingDrain, None))
                        }
                        error => Err(domain_error(error)),
                    };
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok((Admitted, None)),
                CommitOutcome::Retry(_) => Ok((PendingDrain, None)),
                CommitOutcome::Unknown(error) => Ok((Admitted, Some((receipt, error)))),
                CommitOutcome::Failed(error) => Err(db_unavailable(error)),
            }
        })
        .await?;
        if let Some((receipt, error)) = uncertain {
            self.confirm_lifecycle_command(&session, receipt, error)
                .await?;
        }
        if progress == Admitted {
            self.notify_sandbox_admitted(&target.sandbox);
        }
        Ok(progress)
    }

    // formal: blocked — Bind fresh pause admission to the original payer, Sandbox birth and runtime. | MongoDB driver | Inspect the exact episode operation before staging the bounded retained cohort. | credit_pause_requires_current_standing_and_replays_exact_target
    async fn stage_owner_credit_pause(
        &self,
        mut scope: TransactionScope<'_>,
        credit: GuardedCreditPause<'_>,
        member: &str,
    ) -> Result<CreditPauseStage, ApplyError> {
        use CreditPauseProgress::{Admitted, PendingDrain, StandingUnconfirmed, TargetChanged};

        let target = credit.target;
        let OwnerPauseCause::CreditStop(episode) = credit.authority.cause;
        let (payer, _, _) = episode.key();
        let Some(row) = scope
            .find_one(
                &self.sandboxes,
                doc! { "_id": target.sandbox.as_str(), "owner": payer },
            )
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(CreditPauseStage::NoWrite(TargetChanged));
        };
        let durable = read_sandbox(&row).map_err(ApplyError::Domain)?;
        if durable.created_at != target.sandbox_created_at
            || durable.retired_at.is_some()
            || durable.lifecycle.runtime_generation_high_water != target.runtime_generation
        {
            return Ok(CreditPauseStage::NoWrite(TargetChanged));
        }
        let key = credit
            .authority
            .sandbox_key(target)
            .map_err(ApplyError::Domain)?;
        let operation_id =
            DeterministicKeyTree::new(target.sandbox.as_str(), &key, target.runtime_generation)
                .supervisor_operation_key("credit.pause")
                .to_string();
        if matches!(
            durable.status,
            SandboxStatus::Pausing | SandboxStatus::Paused
        ) && row.get_str("op_pause_cause").ok() == Some("credit_stop")
            && durable.operation_lease().is_some_and(|lease| {
                lease.op_kind == MajorOpKind::PauseSandbox && lease.op_id == operation_id
            })
        {
            return Ok(CreditPauseStage::NoWrite(Admitted));
        }
        if !matches_active_target(payer, target, &durable) {
            return Ok(CreditPauseStage::NoWrite(TargetChanged));
        }
        // A persisted owner subject can also name an organizational resource.
        // Its sidecar, when present, must confirm the exact personal custody.
        if let Some(policy) = scope
            .find_one(
                &self.resource_policies,
                doc! { "_id": target.sandbox.as_str() },
            )
            .await
            .map_err(ApplyError::Driver)?
        {
            let policy = crate::store::resource_access::read_inventory_policy(&policy)
                .map_err(|error| corrupt(error.to_string()))?;
            if !policy
                .personal_owner_of(&durable)
                .map_err(|error| corrupt(error.to_string()))?
            {
                return Ok(CreditPauseStage::NoWrite(TargetChanged));
            }
        }
        if durable.pause_eligibility().is_err() {
            return Ok(CreditPauseStage::NoWrite(PendingDrain));
        }
        validate_retained_admission(&row, &durable, AdmissionRequest::Pause)?;
        let owner_epoch = match retained_command_epoch(&row)? {
            0 if durable.operation_lease().is_none() => 1,
            0 => return Err(conflict()),
            epoch => epoch,
        };
        let lease = self
            .retained_successor(&row, MajorOpKind::PauseSandbox, &operation_id, member, None)
            .await?;
        let at = layer2_core::now_rfc3339();
        let (session, paused) = match self
            .stage_pause_cohort(
                scope,
                &durable,
                &row,
                RetainedPause {
                    operation_id: &lease.op_id,
                    owner_member: &lease.owner_member,
                    owner_epoch,
                    at: &at,
                    cause: RetainedPauseCause::CreditStop(credit),
                    notice: None,
                },
                &lease,
            )
            .await?
        {
            PauseCohortStage::Staged(session, paused) => (session, paused),
            PauseCohortStage::Busy => return Ok(CreditPauseStage::NoWrite(PendingDrain)),
            PauseCohortStage::StandingUnconfirmed => {
                return Ok(CreditPauseStage::NoWrite(StandingUnconfirmed));
            }
        };
        let receipt = self
            .mark_lifecycle_command(
                session,
                &row,
                &paused,
                &at,
                SandboxEventKind::StatusChanged {
                    from: SandboxStatus::Active,
                    to: SandboxStatus::Pausing,
                },
            )
            .await?;
        Ok(CreditPauseStage::Staged(receipt))
    }
}

// formal: core — Pass the full stored Agent roster and every receipt's Agent birth to the credit Pause cohort rule. | credit_pause_cohort
pub(super) fn drain_ready(
    expected: &Sandbox,
    agents: &[Agent],
    settled: &[CreditInterruptReceipt],
) -> Result<bool, ApplyError> {
    let members: Vec<_> = agents
        .iter()
        .map(|agent| CreditPauseCohortMember {
            payer: agent.owner.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            birth: CreditPauseAgentBirth {
                agent: agent.id.as_str(),
                created_at: &agent.created_at,
            },
            ready: credit_pause_agent_ready(
                agent.status,
                agent.conversation.active_turn,
                agent.conversation.turn_timeout.is_some(),
                agent.work.is_settled(),
                agent.requested_stop_reason.is_some(),
                agent
                    .conversation
                    .operation
                    .as_ref()
                    .is_some_and(AgentOperationRecord::blocks_dispatch),
                agent
                    .conversation
                    .first_message
                    .as_ref()
                    .is_some_and(|first| {
                        !first.is_terminal() && first.state != FirstMessageDelivery::Queued
                    }),
            ),
        })
        .collect();
    let receipts: Vec<_> = settled
        .iter()
        .map(|receipt| CreditPauseAgentBirth {
            agent: receipt.agent.as_str(),
            created_at: &receipt.agent_created_at,
        })
        .collect();
    match credit_pause_cohort(
        expected.owner.as_str(),
        expected.id.as_str(),
        &members,
        &receipts,
    ) {
        CreditPauseCohort::WrongLineage => Err(corrupt(
            "Credit Pause Agent lineage differs from the parent".into(),
        )),
        CreditPauseCohort::Pending => Ok(false),
        CreditPauseCohort::Ready => Ok(true),
    }
}

// formal: blocked — Observe the current epoch milliseconds for the standing fence. | clock | Convert the BSON clock reading before asking Usage to check freshness. | credit_adapter_does_not_fence_a_stop_after_a_newer_yes_commits
pub(super) fn now_ms() -> Result<u64, ApplyError> {
    u64::try_from(mongodb::bson::DateTime::now().timestamp_millis())
        .map_err(|error| ApplyError::Driver(mongodb::error::Error::custom(error)))
}
