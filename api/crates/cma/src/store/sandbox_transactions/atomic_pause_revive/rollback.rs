use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{MongoSandboxStore, signed};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{FenceCheck, check_fence};
use cma_core_store::retained_provider_readback::revive_rollback_terminal::{
    ReviveRollbackAction as Action, ReviveRollbackCompanion as Companion, ReviveRollbackEvidence,
    ReviveRollbackFence, ReviveRollbackObservation as Seen, ReviveRollbackRevocation,
    revive_rollback_action, revive_rollback_companions, revive_rollback_replay,
    revive_rollback_revocation, revive_rollback_start,
};
use cma_core_store::retained_provider_readback::settlement_rules::{
    SettledCommit, StagedTerminal, settled_commit, staged_terminal,
};
use cma_operation_runner::fenced_timeout::revive_rules::revive_restore_pin;
use layer2_core::sandbox::lifecycle::{OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind};
use mongodb::bson::{self, Bson, Document, doc};

use super::{
    ReviveCredentialRenewal, command_apply_error, conflict, corrupt, db_unavailable, domain_error,
    guarded_error,
};

impl MongoSandboxStore {
    // formal: blocked — Execute the fenced Revive rollback and its exact terminal companions. | MongoDB session, aggregate preparation and BSON encoding | Decide current and replay reads, restore and renewal gates, revocation, paused roster, ordered companion writes, commit and majority readback with the rollback and terminal settlement rules. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::revive_branch_worker_stack::revive_deadline_rollback_fails_the_wake_command_on_two_mib_workers
    pub(crate) async fn publish_rolled_back_revive(
        &self,
        custody: &crate::store::MongoSandboxCredentialStore,
        ctx: &OperationContext,
        rollback: (
            crate::sandbox::worker::fenced_timeout::QuiescenceProof,
            crate::sandbox::worker::fenced_timeout::RollbackCause,
        ),
        failure: layer2_core::sandbox::agent_io::CommandFailure,
        proof_sha256: &str,
        prepare: impl FnOnce(&Sandbox) -> Result<Sandbox, SandboxStoreError>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use crate::store::agent_commands::binding::{
            CommandReviveOperation, REVIVE_TRIGGER_COMMAND, ReviveSettlement, ReviveTriggerOutcome,
        };
        use crate::store::outbox_debts::{
            CredentialTarget, DebtResource, DebtWriter, Origin, PendingIntent, WriterError,
        };
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if !revive_rollback_start(&ctx.resource, ctx.lease.op_kind, ctx.lease.phase) {
            return Ok(Confirmed::Superseded);
        }
        let (proof, cause) = rollback;
        let phase = OpExecPhase::FencingRollback;
        let encoded_cause = bson::serialize_to_bson(&cause)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut current = sandbox_phase_filter(SandboxStatus::Reviving.as_str(), ctx, phase, true)?;
        current.insert("op_rollback_cause", encoded_cause.clone());
        let mut replay = sandbox_phase_filter(SandboxStatus::Paused.as_str(), ctx, phase, false)?;
        replay.insert("op_rollback_cause", encoded_cause);
        replay.insert("op_revive_rollback_sha256", proof_sha256);

        let phases = self.sandbox_phases(SandboxStatus::Reviving.as_str());
        let mut session = self.client.start_session().await.map_err(db_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(db_unavailable)?;
        let mut terminal = None;
        let staged = async {
            let id = ctx.resource_id();
            let fence = match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => ReviveRollbackFence::Current,
                FenceCheck::StaleFence => ReviveRollbackFence::Stale,
                FenceCheck::Superseded => ReviveRollbackFence::Superseded,
            };
            match revive_rollback_action::<Document>(Seen::Fence(fence)) {
                Action::ReadCurrent => {}
                Action::Return(outcome) => return Ok(outcome),
                _ => unreachable!("a fence observation only reads or returns"),
            }
            let current = self
                .sandboxes
                .find_one(current.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?;
            let row = match revive_rollback_action(Seen::Phase(current)) {
                Action::Current(row) => row,
                Action::ReadReplay => {
                    let observed = self
                        .sandboxes
                        .find_one(replay.clone())
                        .projection(doc! {"op_rollback_cause": 1, "op_revive_rollback_sha256": 1})
                        .session(&mut session)
                        .await
                        .map_err(ApplyError::Driver)?;
                    return Ok(early_rollback_replay(&replay, observed.as_ref()));
                }
                _ => unreachable!("a phase observation only supplies the row or reads its replay"),
            };
            let previous = read_sandbox(&row).map_err(ApplyError::Domain)?;
            let restore_pinned = revive_restore_pin(
                previous
                    .lifecycle
                    .home_restore
                    .as_deref()
                    .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
                &ctx.lease.op_id,
            );
            match revive_rollback_action::<Document>(Seen::RestorePin(restore_pinned)) {
                Action::Prepare => {}
                Action::Return(outcome) => return Ok(outcome),
                _ => unreachable!("the restore observation only prepares or returns"),
            }
            let mut next = prepare(&previous).map_err(ApplyError::Domain)?;
            let admitted = ReviveCredentialRenewal::admitted(&row, &previous).map_err(ApplyError::Domain)?;
            let credential_target = match revive_rollback_action::<Document>(Seen::Renewal(admitted)) {
                Action::ReadIssuance(generation) => {
                    let issuance = custody
                        .revive_issuance_for_rollback(&mut session, &previous, ctx, generation)
                        .await?;
                    if let Some((generation, revocation)) = revive_rollback_revocation(generation, issuance) {
                        next.credential.key_generation = generation;
                        next.validate().map_err(|error| corrupt(error.to_string()))?;
                        Some(match revocation {
                            ReviveRollbackRevocation::Key { provider_identity, provider_key_id } =>
                                CredentialTarget::Key { provider_identity, provider_key_id },
                            ReviveRollbackRevocation::Mint { mint_op_id, provider_identity, request_digest } =>
                                CredentialTarget::Mint { mint_op_id, provider_identity, request_digest },
                        })
                    } else {
                        None
                    }
                }
                Action::ReadUnpausedAgent => None,
                _ => unreachable!("a renewal observation only requests or skips issuance"),
            };
            let unpaused = self.agents.find_one(doc! {
                "sandbox_id": previous.id.as_str(),
                "$or": [
                    {"status": {"$in": ["ready", "working", "waiting_approval"]}},
                    {"status": "starting", "record.conversation.active_turn": {"$ne": Bson::Null}},
                    {"status": "starting", "record.conversation.turn_timeout": {"$ne": Bson::Null}},
                ],
            })
            .projection(doc! {"_id": 1})
            .session(&mut session)
            .await
            .map_err(ApplyError::Driver)?;
            match revive_rollback_action(Seen::UnpausedAgent(unpaused)) {
                Action::ReadPausedRoster => {}
                Action::Conflict => return Err(conflict()),
                _ => unreachable!("an unpaused Agent observation only reads the roster or refuses"),
            }
            let agents = self.read_paused_revive_agents(&previous, &mut session).await?;
            let mut fields = sandbox_replacement_fields(&next).map_err(ApplyError::Domain)?;
            fields.insert("op_revive_rollback_sha256", proof_sha256);
            fields.remove("pending_followup_update");
            let paused_agents = agents.iter().map(|agent| agent.id.as_str())
                .collect::<Vec<_>>();
            let event = SandboxEventKind::StatusChanged {
                from: previous.status,
                to: next.status,
            };
            let encode = |error: bson::error::Error| corrupt(error.to_string());
            let write = phases.prepare_phase_r(
                ctx,
                proof,
                cause,
                doc! {"$set": fields, "$unset": {
                    "pending_followup_update": "",
                    "op_retry_at_ms": "",
                    "op_revive_credential_renewal": "",
                    REVIVE_TRIGGER_COMMAND: "",
                }},
                doc! {
                    "wake_failure": bson::serialize_to_bson(&failure).map_err(encode)?,
                    "paused_agents": paused_agents,
                    "event": bson::serialize_to_bson(&event).map_err(encode)?,
                    "credential_target": bson::serialize_to_bson(&credential_target).map_err(encode)?,
                    "previous_revision": signed(previous.revision, "Sandbox revision").map_err(corrupt)?,
                },
            ).map_err(ApplyError::Domain)?;
            let outcome = phases.publish_terminal_in_session(&write, &mut session).await?;
            let companions = match revive_rollback_companions(outcome, credential_target, &agents, (failure.at.clone(), event)) {
                Ok(companions) => companions,
                Err(outcome) => return Ok(outcome),
            };
            for companion in companions {
                match companion {
                    Companion::Revoke(target) => {
                        let origin = Origin {
                            resource: DebtResource::Sandbox(previous.id.clone()),
                            sandbox_id: previous.id.clone(),
                            owner_id: previous.owner.clone(),
                            op_id: ctx.lease.op_id.clone(),
                            op_fence: ctx.lease.originating_fence(),
                            write_fence: ctx.lease.op_fence,
                        };
                        let now_ms = phases.server_time_ms().await.map_err(ApplyError::Domain)?;
                        self.outbox_debts()
                            .upsert_pending(
                                &mut session,
                                &origin,
                                &[PendingIntent::CredentialRevoke(vec![target])],
                                now_ms,
                            )
                            .await
                            .map_err(|error| match error {
                                WriterError::Mongo(error) => ApplyError::Driver(error),
                                WriterError::StaleFence | WriterError::Superseded => conflict(),
                                error => corrupt(error.to_string()),
                            })?;
                    }
                    Companion::SettleTrigger => self.settle_revive_trigger(
                        &mut session,
                        CommandReviveOperation {
                            sandbox_id: &previous.id,
                            op_id: &ctx.lease.op_id,
                            op_fence: ctx.lease.op_fence,
                        },
                        &row,
                        ReviveTriggerOutcome::RolledBack(&failure),
                    )
                    .await
                    .map_err(command_apply_error)?,
                    Companion::SettleAgent(agent) => {
                        self.settle_revive(
                            &mut session,
                            CommandReviveOperation {
                                sandbox_id: &previous.id,
                                op_id: &ctx.lease.op_id,
                                op_fence: ctx.lease.op_fence,
                            },
                            &agent.id,
                            SandboxStatus::Paused,
                            ReviveSettlement::Failed(failure.clone()),
                        )
                        .await
                        .map_err(command_apply_error)?;
                    }
                    Companion::RecordUsage => crate::store::sandbox_usage::save::record_saved(
                        self,
                        &mut session,
                        &next,
                        previous.revision,
                    )
                    .await?,
                    Companion::AppendEvent((at, event)) => {
                        crate::store::sandbox_events::append_in_transaction(
                            self,
                            &mut session,
                            &next.id,
                            at,
                            event,
                        )
                        .await?;
                    }
                }
            }
            terminal = Some(write);
            Ok(Confirmed::Applied(()))
        }
        .await;
        let result = match staged_terminal(staged, terminal) {
            StagedTerminal::Commit(write) => {
                match settled_commit(commit_transaction(&mut session).await) {
                    SettledCommit::Applied => Confirmed::Applied(()),
                    SettledCommit::ReadBack(error) => {
                        phases
                            .confirm_revive_terminal_commit(&session, &write, error)
                            .await?
                    }
                    SettledCommit::Unavailable(error) => {
                        return Err(db_unavailable(error));
                    }
                }
            }
            StagedTerminal::Abort(outcome) => {
                session.abort_guarded().await.map_err(db_unavailable)?;
                return outcome.map_err(domain_error);
            }
        };
        if let Some(wake) = &self.agent_command_admitted {
            wake.notify_one();
        }
        self.sandbox_admitted.notify_one();
        tracing::info!(
            sandbox_id = %ctx.sandbox_id,
            operation_id = %ctx.lease.op_id,
            fence = ctx.lease.op_fence,
            cause = ?cause,
            receipt_sha256 = %proof_sha256,
            "Revive rollback publication confirmed"
        );
        Ok(result)
    }
}

// formal: blocked — Project the rollback cause and proof digest from the prepared predicate and its returned row. | BSON scalar projection | The same-session phase read supplies custody, and revive_rollback_replay compares both actual scalar fields. | store::sandbox_controls::atomic_pause_revive::rollback::tests::early_revive_rollback_replay_requires_scalar_cause_and_proof
fn early_rollback_replay(expected: &Document, observed: Option<&Document>) -> Confirmed<()> {
    fn evidence(row: &Document) -> ReviveRollbackEvidence<'_> {
        ReviveRollbackEvidence {
            cause: row.get_str("op_rollback_cause").ok(),
            proof_sha256: row.get_str("op_revive_rollback_sha256").ok(),
        }
    }

    revive_rollback_replay(evidence(expected), observed.map(evidence))
}

#[cfg(test)]
#[path = "rollback_tests.rs"]
mod tests;
