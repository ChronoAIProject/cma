use std::time::{Duration, SystemTime};

use super::{adapter_error, store_error, ImageUpdateBoot, ImageUpdateReceipt, NativeImageUpdate};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::lifecycle::removed_agent_stops::stop_removed_agents;
use crate::sandbox::worker::lifecycle::reopen_owned::{
    ReopenAttempt, ReopenAuthority, RetainedReopenBatch,
};
use crate::sandbox::worker::lifecycle::support::{
    retained_reopen_agent_mutations, RetainedEffectError,
};
use crate::sandbox::worker::with_confirmed_sandbox_receiver;
use crate::sandbox::{runtime_options, CredentialCustodyError, SandboxCredentialCustody};
use crate::store::{ImageUpdateBatchDispatch, ImageUpdatePublication, ImageUpdateReopenChanges};
use cma_operation_runner::fenced_timeout::{
    image_provider_rules::{
        image_reopen_authority, image_reopen_dispatch, image_reopen_lease, image_reopen_material,
        ImageReopenAttempt, ImageReopenMaterialRead, ImageReopenMaterialStep,
    },
    image_update_rules::image_credential,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{RuntimeBinding, SandboxStatus};
use layer3_adapter::wire::v4::{AgentProcessPlan, CredentialPlan, ReopenAgent, RuntimeIdentity};
use layer3_adapter::{
    AdapterError, AgentOpenRequest, ConversationId, RuntimeCredential, RuntimeHandle,
};
use sha2::{Digest, Sha256};

impl NativeImageUpdate {
    /// Allocate the reopen publication before Phase C or the rollback reopen
    /// polls it. Boxing inside an async caller would still reserve its
    /// construction temporary on that stack.
    pub(super) fn commit_reopen<'a>(
        &'a self,
        ctx: &'a OperationContext,
        receipt: ImageUpdateReceipt,
        rollback: Option<(QuiescenceProof, RollbackCause)>,
    ) -> BoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
        Box::pin(self.commit_reopen_inner(ctx, receipt, rollback))
    }

    async fn commit_reopen_inner(
        &self,
        ctx: &OperationContext,
        receipt: ImageUpdateReceipt,
        rollback: Option<(QuiescenceProof, RollbackCause)>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let ImageUpdateReceipt {
            context,
            dispatch,
            batch,
            credential,
            image,
            attempt,
        } = receipt;
        let mut expected = ctx.clone();
        expected.owner_epoch = context.owner_epoch;
        expected.lease.lease_until_ms = context.lease.lease_until_ms;
        if expected != context {
            return Ok(Confirmed::Superseded);
        }
        let ctx = &context;
        let receipt_bytes = serde_json::to_vec(batch.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let receipt_sha256 = format!("{:x}", Sha256::digest(receipt_bytes));
        let now_ms = self
            .store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await?;
        let now = u64::try_from(now_ms)
            .ok()
            .and_then(|ms| SystemTime::UNIX_EPOCH.checked_add(Duration::from_millis(ms)))
            .ok_or_else(|| {
                SandboxStoreError::Corrupt("invalid image update publication time".into())
            })?;
        let at = layer2_core::rfc3339_at(now);
        let target_succeeded = rollback.is_none();
        let result = self
            .store
            .publish_image_update_reopen(
                ctx,
                ImageUpdatePublication {
                    dispatch: &dispatch,
                    receipt_sha256: &receipt_sha256,
                    custody: self.custody.as_ref(),
                    credential: &credential,
                    rollback,
                },
                |current| {
                    let lease = current
                        .sandbox
                        .operation_lease()
                        .ok_or(SandboxStoreError::Conflict)?;
                    let reopen = ReopenAuthority {
                        lease,
                        originating_fence: lease.originating_fence(),
                        owner_epoch: ctx.owner_epoch,
                        runtime: dispatch.receiver.clone(),
                        attempt,
                        now_ms,
                    };
                    let handle = RuntimeHandle::new(&dispatch.runtime_id);
                    let verified = batch
                        .verify_publication(&reopen, &handle, &current.agents)
                        .map_err(|error| match error {
                            AdapterError::Rejected(_) => SandboxStoreError::Conflict,
                            other => SandboxStoreError::Corrupt(other.to_string()),
                        })?;
                    let generation = dispatch.receiver.generation;
                    let agents = retained_reopen_agent_mutations(
                        &verified,
                        &current.agents,
                        generation,
                        &at,
                    )?;
                    let attachments = agents
                        .iter()
                        .filter_map(|change| {
                            let id = &change.agent.id;
                            verified
                                .attachment_identity(id)
                                .map(|identity| (id.clone(), identity))
                        })
                        .collect();
                    let mut next = current.sandbox;
                    next.require_unpublished_runtime_quiescence()
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    next.lifecycle.unpublished_recovery = None;
                    next.lifecycle.unpublished_recovery_attempted = false;
                    next.runtime = Some(RuntimeBinding {
                        runtime_id: handle.0,
                        boot_id: Some(dispatch.receiver.boot_id.clone()),
                        runtime_version: image.clone(),
                        provision_generation: Some(generation),
                        bound_at: at.clone(),
                    });
                    next.lifecycle.suspended_runtime = None;
                    next.lifecycle.runtime_generation_high_water = generation;
                    if target_succeeded {
                        next.complete_runtime_update_publication(&at)
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    }
                    next.lifecycle.home_recovery = None;
                    next.lifecycle.rollback_image = None;
                    next.lifecycle.paused_notice = None;
                    next.transition(SandboxStatus::Active, at.clone(), None)
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    next.validate()
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    Ok(ImageUpdateReopenChanges {
                        next,
                        agents,
                        attachments,
                        tombstones: verified.acknowledged_tombstones().to_vec(),
                    })
                },
            )
            .await?;
        if matches!(result, Confirmed::Applied(()) | Confirmed::Replayed(())) {
            tracing::info!(
                sandbox_id = %ctx.sandbox_id, operation_id = %ctx.lease.op_id,
                generation = dispatch.receiver.generation, boot_id = %dispatch.receiver.boot_id,
                home_identity = %dispatch.receiver.home_identity, %image, %receipt_sha256,
                "Image update reopen publication confirmed"
            );
        }
        Ok(result)
    }

    // formal: blocked — Carry the original credential, participant batch and receiver through confirmed dispatch, Stop, and reopen. | Credential custody, MongoDB and Runtime provider ports | Use the admitted image leg, validate the original material and renewed lease, then await the original receipt after confirmed dispatch and ordered Stop. | sandbox::worker_tests::native_suspension_tests::runtime_update_tests::b4_mongo_contracts::runtime_update_worker_reopens_original_conversation_on_same_pvc_after_lost_ack
    pub(super) async fn reopen(
        &self,
        boot: ImageUpdateBoot,
        attempt: ReopenAttempt,
    ) -> Result<ImageUpdateReceipt, PhaseBError> {
        let ctx = &boot.context;
        let sandbox = &boot.sandbox;
        let leg = match attempt {
            ReopenAttempt::UpdateTarget => ImageReopenAttempt::Target(ctx.lease.deadline_at_ms),
            ReopenAttempt::UpdateRollback { deadline_at_ms } => {
                ImageReopenAttempt::Rollback(deadline_at_ms)
            }
            ReopenAttempt::Revive => ImageReopenAttempt::Revive,
        };
        let (authority, deadline_at_ms) = image_reopen_authority(
            sandbox.credential.current.as_ref(),
            sandbox.credential.pending.as_ref(),
            leg,
        )
        .ok_or(PhaseBError::Fatal)?;
        // Managed material must cover the whole admitted leg, including a
        // replay after a delayed receiver acknowledgement.
        let managed = sandbox.credential.source.is_managed();
        let expires = managed
            .then(|| layer2_core::seconds_from_rfc3339(&authority.expires_at))
            .flatten();
        if !image_credential(managed, expires, deadline_at_ms) {
            return Err(PhaseBError::Fatal);
        }
        let material = self
            .custody
            .get(&sandbox.id, authority.generation)
            .await
            .map_err(|error| match error {
                CredentialCustodyError::Unavailable(_) => {
                    PhaseBError::RetryAfter(Duration::from_secs(1))
                }
                _ => PhaseBError::Fatal,
            })?
            .filter(|material| {
                let mut step = image_reopen_material(ImageReopenMaterialRead::Identity {
                    sandbox: (material.sandbox_id.as_str(), sandbox.id.as_str()),
                    owner: (material.owner.as_str(), sandbox.owner.as_str()),
                    source: material.source == sandbox.credential.source,
                    authority: &material.authority == authority,
                });
                loop {
                    step = match step {
                        ImageReopenMaterialStep::CheckSource => image_reopen_material(
                            ImageReopenMaterialRead::Source(material.matches_source()),
                        ),
                        ImageReopenMaterialStep::CheckConnection => {
                            image_reopen_material(ImageReopenMaterialRead::Connection(
                                material.matches_connection(sandbox),
                            ))
                        }
                        ImageReopenMaterialStep::Done(allowed) => return allowed,
                    };
                }
            })
            .ok_or(PhaseBError::Fatal)?;
        let inputs = self
            .store
            .read_image_update_participants(ctx)
            .await
            .map_err(store_error)?
            .ok_or(PhaseBError::CustodyLost)?;
        // `ctx` keeps the expiry admitted before the boot, and `inputs`
        // keeps the one in the snapshot the participants were collected
        // from. Renewal can extend custody after either. Sample the clock
        // first, then re-read the live custody behind the server's `$$NOW`
        // guard: custody found live after the sample was live at it. Only a
        // lease that really expired loses custody.
        let now_ms = self
            .store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .map_err(store_error)?;
        let lease = self
            .store
            .read_image_update_live_lease(ctx)
            .await
            .map_err(store_error)?;
        if !image_reopen_lease(lease.as_ref(), &inputs.lease, now_ms) {
            return Err(PhaseBError::CustodyLost);
        }
        let lease = lease.ok_or(PhaseBError::CustodyLost)?;
        let key = ctx
            .keys()
            .supervisor_operation_key("update.reopen_launch_plan");
        let slots = inputs
            .slots
            .iter()
            .map(|(agent, worktree)| {
                let options = runtime_options(agent, sandbox, worktree);
                let conversation = agent
                    .conversation
                    .conversation_id
                    .as_deref()
                    .ok_or(PhaseBError::Fatal)?;
                let open =
                    AgentOpenRequest::new(key.as_str(), options, Some(conversation.to_owned()));
                let launch = layer3_adapter::codex::render_launch(&open).map_err(adapter_error)?;
                Ok((
                    agent,
                    ReopenAgent {
                        agent_id: open.options.slot,
                        conversation_id: ConversationId::new(conversation),
                        cwd: open.options.working_directory,
                        home: open.options.home_directory,
                        launch: AgentProcessPlan {
                            program: launch.program,
                            args: launch.args,
                            env: launch.env,
                        },
                    },
                ))
            })
            .collect::<Result<Vec<_>, PhaseBError>>()?;
        let receiver = RuntimeIdentity {
            sandbox_id: boot.observed.sandbox_id,
            generation: boot.observed.generation,
            home_identity: boot.observed.home_identity,
            boot_id: boot.observed.boot_id,
        };
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &lease,
                originating_fence: lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime: receiver.clone(),
                attempt,
                now_ms,
            },
            CredentialPlan {
                value: RuntimeCredential::new(material.value.expose()),
                custody_generation: Some(authority.generation),
                github_route: material.github_route,
            },
            inputs.tombstones,
            slots,
        )
        .map_err(adapter_error)?;
        let batch_identity = batch
            .dispatch_identity(&boot.runtime)
            .map_err(adapter_error)?;
        let dispatch = ImageUpdateBatchDispatch {
            runtime_id: batch_identity.runtime_id.clone(),
            receiver,
            payload_sha256: batch_identity.payload_sha256.clone(),
            tombstones: batch.request().request.pending_dir_tombstones.clone(),
        };
        let confirmed = self
            .store
            .confirm_image_update_batch_dispatch(ctx, &dispatch)
            .await
            .map_err(store_error)?;
        if !image_reopen_dispatch(confirmed) {
            return Err(PhaseBError::CustodyLost);
        }
        stop_removed_agents(
            &self.store,
            self.adapter.as_ref(),
            self.owners.as_deref(),
            ctx,
            &boot.runtime,
            &batch_identity,
            &batch,
        )
        .await
        .map_err(RetainedEffectError::phase_b)?;
        let batch = with_confirmed_sandbox_receiver(
            ctx,
            &boot.runtime,
            &dispatch.receiver,
            batch.send(self.adapter.as_ref(), &boot.runtime, &batch_identity),
        )
        .await
        .map_err(store_error)?
        .ok_or(PhaseBError::CustodyLost)?
        .map_err(adapter_error)?;
        Ok(ImageUpdateReceipt {
            context: boot.context,
            dispatch,
            batch,
            credential: authority.clone(),
            image: boot.image,
            attempt,
        })
    }
}
