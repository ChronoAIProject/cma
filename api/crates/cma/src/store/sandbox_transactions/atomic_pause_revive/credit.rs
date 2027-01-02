use cma_core_store::credit_standing::owner_pause::drain_agent::{
    credit_pause_drain_agent, CreditPauseAgentFacts,
};
use cma_core_store::credit_standing::owner_pause::pause_admission::{
    credit_pause_action_allowed, credit_pause_fresh_route, credit_pause_incarnation_matches,
    credit_pause_owner_epoch, credit_pause_retained_replay, CreditPauseFreshRoute,
};
use cma_core_store::credit_standing::owner_pause::stop_commit::{
    credit_pause_transaction, credit_stop_commit_effect, CreditPauseFailure, CreditPauseStage,
    CreditPauseTransaction, CreditStopCommitEffect, CreditStopWrite,
};
use cma_core_store::credit_standing::owner_pause::{
    credit_pause_cohort, CreditPauseAgentBirth, CreditPauseCohort, CreditPauseCohortMember,
    CreditPauseCoordinates, CreditPauseSnapshot, OwnerPauseCause,
};
use cma_core_store::credit_standing::CreditStopTarget;
use layer2_core::sandbox::lifecycle::{AdmissionRequest, MajorOpKind};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox, SandboxEventKind, SandboxStatus};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::doc;

use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agent_ownership::admission::{store_deadline, AdmittedOpenError};
use crate::store::credit_stop::{
    credit_commit, matches_active_target, CreditInterruptReceipt, CreditPauseAuthority,
    CreditPauseProgress,
};
use crate::store::sandbox_mongo::{commit_transaction, is_confirmed_body_retry, MongoSandboxStore};
use crate::store::sandboxes::read_sandbox;
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};

use super::super::transaction::validate_retained_admission;
use super::admission::PauseCohortStage;
use super::command::{retained_command_epoch, LifecycleCommandReceipt};
use super::{
    conflict, corrupt, db_unavailable, domain_error, ApplyError, RetainedPause, RetainedPauseCause,
};

#[path = "credit/agent.rs"]
mod agent;
use agent::{first_message_state, operation_state, skill_state};

pub(in crate::store) struct GuardedCreditPause<'a> {
    pub(super) target: &'a CreditStopTarget,
    pub(super) authority: CreditPauseAuthority<'a>,
    pub(super) settled: &'a [CreditInterruptReceipt],
}

impl MongoSandboxStore {
    // formal: blocked — Commit a credit-owned retained Pause and confirm its exact receipt on an uncertain commit. | MongoDB driver | Apply credit_pause_action_allowed before opening a session and credit_pause_transaction before credit_stop_commit_effect. | credit_pause_requires_current_standing_and_replays_exact_target
    pub(crate) async fn admit_owner_credit_pause(
        &self,
        target: &CreditStopTarget,
        authority: CreditPauseAuthority<'_>,
        settled: &[CreditInterruptReceipt],
    ) -> Result<CreditPauseProgress, SandboxStoreError> {
        use CreditPauseProgress::{Admitted, PendingDrain, TargetChanged};

        if !credit_pause_action_allowed(&target.action) {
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
            let staged = staged.map_err(|error| match error {
                ApplyError::Domain(SandboxStoreError::Conflict) => CreditPauseFailure::Conflict,
                ApplyError::Driver(error) => CreditPauseFailure::Driver {
                    confirmed_retry: is_confirmed_body_retry(&error),
                    error: ApplyError::Driver(error),
                },
                error @ ApplyError::Domain(_) => CreditPauseFailure::Domain(error),
            });
            let receipt = match credit_pause_transaction(staged) {
                CreditPauseTransaction::AbortWithProgress(progress) => {
                    session.abort_guarded().await.map_err(db_unavailable)?;
                    return Ok((progress, None));
                }
                CreditPauseTransaction::AbortAndWait => {
                    let _ = session.abort_guarded().await;
                    return Ok((PendingDrain, None));
                }
                CreditPauseTransaction::AbortAndPropagate(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(domain_error(error));
                }
                CreditPauseTransaction::Commit(receipt) => receipt,
            };
            let commit = credit_commit(commit_transaction(&mut session).await);
            match credit_stop_commit_effect(CreditStopWrite::Pause, commit) {
                CreditStopCommitEffect::Notify => Ok((Admitted, None)),
                CreditStopCommitEffect::Pending => Ok((PendingDrain, None)),
                CreditStopCommitEffect::ConfirmPause(error) => {
                    Ok((Admitted, Some((receipt, error))))
                }
                CreditStopCommitEffect::Unavailable(error) => Err(db_unavailable(error)),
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

    // formal: blocked — Bind fresh Pause admission to the original payer, Sandbox birth and runtime. | MongoDB driver | Apply credit_pause_incarnation_matches, credit_pause_retained_replay, credit_pause_fresh_route and credit_pause_owner_epoch before staging the guarded cohort. | credit_pause_requires_current_standing_and_replays_exact_target
    async fn stage_owner_credit_pause(
        &self,
        mut scope: TransactionScope<'_>,
        credit: GuardedCreditPause<'_>,
        member: &str,
    ) -> Result<CreditPauseStage<CreditPauseProgress, LifecycleCommandReceipt>, ApplyError> {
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
        if !credit_pause_incarnation_matches(
            CreditPauseCoordinates {
                payer,
                sandbox: target.sandbox.as_str(),
                created_at: &target.sandbox_created_at,
                generation: target.runtime_generation,
            },
            CreditPauseSnapshot {
                payer: durable.owner.as_str(),
                sandbox: durable.id.as_str(),
                created_at: &durable.created_at,
                status: durable.status,
                retired_at: durable.retired_at.as_deref(),
                generation: durable
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.provision_generation),
                generation_high_water: durable.lifecycle.runtime_generation_high_water,
            },
        ) {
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
        if credit_pause_retained_replay(
            durable.status,
            row.get_str("op_pause_cause").ok(),
            durable
                .operation_lease()
                .map(|lease| (lease.op_kind, lease.op_id.as_str())),
            &operation_id,
        ) {
            return Ok(CreditPauseStage::NoWrite(Admitted));
        }
        if !matches_active_target(payer, target, &durable) {
            return Ok(CreditPauseStage::NoWrite(TargetChanged));
        }
        // A persisted owner subject can also name an organizational resource.
        // Its sidecar, when present, must confirm the exact personal custody.
        let personal = if let Some(policy) = scope
            .find_one(
                &self.resource_policies,
                doc! { "_id": target.sandbox.as_str() },
            )
            .await
            .map_err(ApplyError::Driver)?
        {
            let policy = crate::store::resource_access::read_inventory_policy(&policy)
                .map_err(|error| corrupt(error.to_string()))?;
            Some(
                policy
                    .personal_owner_of(&durable)
                    .map_err(|error| corrupt(error.to_string()))?,
            )
        } else {
            None
        };
        match credit_pause_fresh_route(personal, durable.pause_eligibility().is_ok()) {
            CreditPauseFreshRoute::TargetChanged => {
                return Ok(CreditPauseStage::NoWrite(TargetChanged))
            }
            CreditPauseFreshRoute::PendingDrain => {
                return Ok(CreditPauseStage::NoWrite(PendingDrain))
            }
            CreditPauseFreshRoute::Stage => {}
        }
        validate_retained_admission(&row, &durable, AdmissionRequest::Pause)?;
        let owner_epoch = credit_pause_owner_epoch(
            retained_command_epoch(&row)?,
            durable.operation_lease().is_some(),
        )
        .ok_or_else(conflict)?;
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

// formal: no decision — Forward the stored roster to cma_core_store::credit_standing::owner_pause::drain_agent::credit_pause_drain_agent and cma_core_store::credit_standing::owner_pause::credit_pause_cohort.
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
            ready: credit_pause_drain_agent(&CreditPauseAgentFacts {
                status: agent.status,
                turn: agent.conversation.active_turn,
                timeout: agent.conversation.turn_timeout.is_some(),
                operation_lease: agent.operation_lease().is_some(),
                cleanup_count: agent.work.cleanup_debt.len(),
                cleanup_not_before: agent.work.cleanup_not_before.as_deref(),
                latest_skill: agent
                    .work
                    .live_skills
                    .last()
                    .map(|skill| skill_state(skill.status)),
                requested_stop: agent.requested_stop_reason.is_some(),
                operation: agent
                    .conversation
                    .operation
                    .as_ref()
                    .map(|record| operation_state(record.state)),
                first_message: agent
                    .conversation
                    .first_message
                    .as_ref()
                    .map(|record| first_message_state(record.state)),
            }),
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
