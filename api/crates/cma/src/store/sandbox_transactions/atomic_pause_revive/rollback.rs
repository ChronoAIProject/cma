use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext};
use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::sandboxes::{read_sandbox, sandbox_replacement_fields};
use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind};
use mongodb::bson::{self, doc, Bson};

use super::{
    command_apply_error, conflict, corrupt, db_unavailable, domain_error, guarded_error,
    ReviveCredentialRenewal,
};

impl MongoSandboxStore {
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
        use crate::sandbox::worker::fenced_timeout::OperationResource;
        use cma_operation_runner::fenced_timeout::revive_rules::{
            revive_rollback_claim, ReviveRollbackClaim,
        };
        use crate::store::agent_commands::binding::{
            CommandReviveOperation, ReviveSettlement, ReviveTriggerOutcome, REVIVE_TRIGGER_COMMAND,
        };
        use crate::store::outbox_debts::{
            CredentialTarget, DebtResource, DebtWriter, Origin, PendingIntent, WriterError,
        };
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::sandbox_transactions::ReviveIssuanceDisposition;
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use crate::store::work_schema::sandbox_phase_filter;

        if ctx.resource != OperationResource::Sandbox
            || ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::FencingRollback
        {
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
            match check_fence(&self.sandboxes, &mut session, id, ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            }
            let Some(row) = self
                .sandboxes
                .find_one(current.clone())
                .session(&mut session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return if self
                    .sandboxes
                    .find_one(replay.clone())
                    .projection(doc! {"_id": 1})
                    .session(&mut session)
                    .await
                    .map_err(ApplyError::Driver)?
                    .is_some()
                {
                    Ok(Confirmed::Replayed(()))
                } else {
                    Ok(Confirmed::Superseded)
                };
            };
            let previous = read_sandbox(&row).map_err(ApplyError::Domain)?;
            // A restore can pin the Home after the provider has confirmed absence.
            // Recheck the actual parent before staging any terminal effects.
            if !revive_rollback_claim(ReviveRollbackClaim {
                resource: &ctx.resource,
                claimed_sandbox: ctx.sandbox_id.as_str(),
                observed_sandbox: previous.id.as_str(),
                kind: ctx.lease.op_kind,
                phase: ctx.lease.phase,
                status: previous.status,
                generation: ctx.runtime_generation,
                high_water: previous.lifecycle.runtime_generation_high_water,
                operation: &ctx.lease.op_id,
                restore: previous
                    .lifecycle
                    .home_restore
                    .as_ref()
                    .map(|restore| (restore.operation_id.as_str(), restore.receipt.is_some())),
            }) {
                return Ok(Confirmed::Superseded);
            }
            let mut next = prepare(&previous).map_err(ApplyError::Domain)?;
            let mut credential_target = None;
            if let Some(generation) = ReviveCredentialRenewal::admitted(&row, &previous)? {
                credential_target = match custody
                    .revive_issuance_for_rollback(&mut session, &previous, ctx, generation)
                    .await?
                {
                    ReviveIssuanceDisposition::NoDispatch => None,
                    ReviveIssuanceDisposition::Accepted { provider_identity, provider_key_id } => {
                        Some(CredentialTarget::Key { provider_identity, provider_key_id })
                    }
                    ReviveIssuanceDisposition::Unknown { mint_op_id, provider_identity, request_digest } => {
                        Some(CredentialTarget::Mint { mint_op_id, provider_identity, request_digest })
                    }
                };
                if credential_target.is_some() {
                    next.credential.key_generation = generation;
                    next.validate().map_err(|error| corrupt(error.to_string()))?;
                }
            }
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
            if unpaused.is_some() {
                return Err(conflict());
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
            if outcome != Confirmed::Applied(()) {
                return Ok(outcome);
            }
            if let Some(target) = credential_target {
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
            self.settle_revive_trigger(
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
            .map_err(command_apply_error)?;
            for agent in &agents {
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
            crate::store::sandbox_usage::save::record_saved(
                self,
                &mut session,
                &next,
                previous.revision,
            )
            .await?;
            crate::store::sandbox_events::append_in_transaction(
                self,
                &mut session,
                &next.id,
                failure.at,
                event,
            )
            .await?;
            terminal = Some(write);
            Ok(Confirmed::Applied(()))
        }
        .await;
        let result = match (staged, terminal) {
            (Ok(Confirmed::Applied(())), Some(write)) => {
                match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => Confirmed::Applied(()),
                    CommitOutcome::Unknown(error) => {
                        phases
                            .confirm_terminal_commit(&session, &write, error)
                            .await?
                    }
                    CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                        return Err(db_unavailable(error));
                    }
                }
            }
            (outcome, _) => {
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
