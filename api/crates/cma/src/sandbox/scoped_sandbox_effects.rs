//! Connect numbered Sandbox dispatch to the production operation providers.

use std::sync::{Arc, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use cma_operation_runner::fenced_timeout::create_prepared::publish_prepared;
use cma_operation_runner::fenced_timeout::sandbox_terminal_rules::{
    sandbox_forward_receipt, sandbox_rollback_receipt, sandbox_terminal_trace,
    SandboxForwardReceipt, SandboxRollbackReceipt,
};
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
use layer2_core::sandbox::Sandbox;
use layer3_adapter::RetainedStartupPolicyPredecessor;

use super::{
    agent_worker::AgentWorker,
    credential::ManagedSandboxCredentials,
    native_image_update::{ImageUpdateReceipt, ImageUpdateRollbackReceipt, NativeImageUpdate},
    worker::{
        credential_rotation::CredentialReceiverProof,
        execution::{CreatePath, SandboxOperationEffects},
        fenced_timeout::{
            constructed, Confirmed, ExecError, OperationContext, PhaseBError, QuiescenceProof,
            RollbackCause,
        },
        lifecycle::native_pause_revive::{
            RetainedPauseReceipt, RetainedReviveBatch, RetainedReviveRollback,
        },
        native_create::{ColdCreateReceipt, CreateRollbackReceipt, PreparedCreateReceipt},
        SandboxReceiverCustody, SandboxWorker,
    },
};
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

pub(in crate::sandbox) fn trace_dispatch(ctx: &OperationContext, event: &'static str) {
    if tracing::enabled!(target: "cma_sandbox_dispatch", tracing::Level::DEBUG) {
        use sha2::{Digest, Sha256};
        tracing::debug!(
            target: "cma_sandbox_dispatch",
            parent: None,
            event,
            kind = ?ctx.lease.op_kind,
            sandbox_sha256 = %format_args!("{:x}", Sha256::digest(ctx.sandbox_id.as_str())),
            operation_sha256 = %format_args!("{:x}", Sha256::digest(&ctx.lease.op_id)),
            op_fence = ctx.lease.op_fence,
            receiver_epoch = ctx.owner_epoch,
            runtime_generation = ctx.runtime_generation,
            "Sandbox operation dispatch"
        );
    }
}

#[derive(Clone)]
pub(super) struct SandboxReceiver(pub(super) Arc<dyn SandboxReceiverCustody>);

#[async_trait::async_trait]
impl SandboxReceiverCustody for SandboxReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        self.0.confirm_operation(scope, claim).await
    }

    // formal: blocked — Async trait forwards the exact operation renewal to the receiver custody port. | receiver_renewal::renewal_deadline
    async fn renew_operation_receiver(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
        receiver: &ConfirmedSandboxReceiver,
        previous: tokio::time::Instant,
    ) -> Result<Option<tokio::time::Instant>, SandboxStoreError> {
        self.0
            .renew_operation_receiver(scope, claim, receiver, previous)
            .await
    }

    async fn confirm_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        owner_epoch: u64,
    ) -> Result<Option<CredentialReceiverProof>, SandboxStoreError> {
        self.0
            .confirm_active_credential_receiver(scope, sandbox, owner_epoch)
            .await
    }
}

pub(super) struct RetainedSandboxEffects {
    // The Sandbox worker owns this registration.
    pub(super) worker: Weak<SandboxWorker>,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) managed_credentials: Option<Arc<ManagedSandboxCredentials>>,
    pub(super) credential_store: Arc<MongoSandboxCredentialStore>,
    pub(super) image_update: NativeImageUpdate,
}

pub(super) struct ComposedSandboxEffects {
    effects: RetainedSandboxEffects,
    agent_worker: Arc<AgentWorker>,
}

impl RetainedSandboxEffects {
    pub(super) fn with_agent_worker(
        self,
        agent_worker: Arc<AgentWorker>,
    ) -> ComposedSandboxEffects {
        ComposedSandboxEffects {
            effects: self,
            agent_worker,
        }
    }

    fn worker(&self) -> Result<Arc<SandboxWorker>, SandboxStoreError> {
        self.worker
            .upgrade()
            .ok_or_else(|| SandboxStoreError::Unavailable("Sandbox worker has drained".into()))
    }

    fn phase_b_worker(&self) -> Result<Arc<SandboxWorker>, PhaseBError> {
        self.worker().map_err(|_| PhaseBError::CustodyLost)
    }

    // formal: blocked — Route the exact receipt with the sampled publication timestamp, then trace only Applied. | Async Store and wall clock | sandbox_forward_receipt and sandbox_terminal_trace select the writer and trace. Prepared attachment and Revive timestamp keep their existing owners. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install
    async fn commit_phase_c_with(
        &self,
        ctx: &OperationContext,
        receipt: RetainedReceipt,
        agent_worker: Option<&AgentWorker>,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let now = SystemTime::now();
        let at = layer2_core::rfc3339_at(now);
        let (store, custody) = (&self.store, &self.credential_store);
        let receipt = sandbox_forward_receipt(ctx.lease.op_kind, receipt).ok_or(
            SandboxStoreError::InvalidTransaction(
                "receipt does not match the admitted Sandbox operation",
            ),
        )?;
        let publication = match receipt {
            RetainedReceipt::ColdCreate(receipt) => {
                constructed(|| store.commit_cold_create(ctx, custody, *receipt, &at)).await
            }
            RetainedReceipt::PreparedCreate(receipt) => {
                let prepared =
                    AgentWorker::prepared_ready_targets(&receipt, ctx.runtime_generation);
                let write = constructed(|| store.commit_prepared_create(ctx, custody, *receipt, &at));
                let wake = async || {
                    if let Some(worker) = agent_worker {
                        worker
                            .attach_prepared_ready(store, &ctx.sandbox_id, &prepared)
                            .await;
                    } else {
                        store.notify_prepared_agent_command_ready(&ctx.sandbox_id);
                    }
                };
                if self
                    .worker
                    .upgrade()
                    .is_some_and(|worker| worker.prepared_create_engine_enabled())
                {
                    publish_prepared(write, wake).await
                } else {
                    let result = write.await;
                    if matches!(
                        &result,
                        Ok(Confirmed::Applied(()) | Confirmed::Replayed(()))
                    ) {
                        wake().await;
                    }
                    result
                }
            }
            RetainedReceipt::Pause(receipt) => {
                let worker = self.worker()?;
                constructed(|| worker.publish_admitted_pause(store, ctx, receipt, &at)).await
            }
            RetainedReceipt::Revive(receipt) => {
                let now_ms = now
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                    .ok_or(SandboxStoreError::InvalidTransaction(
                        "invalid publication time",
                    ))?;
                constructed(|| receipt.publish(store, ctx, now_ms, &at)).await
            }
            RetainedReceipt::ImageUpdate(receipt) => {
                constructed(|| self.image_update.commit_target(ctx, *receipt)).await
            }
        };
        if let Some(event) = sandbox_terminal_trace(&publication) {
            trace_dispatch(ctx, event);
        }
        publication
    }
}

pub(super) type RetainedReceipt = SandboxForwardReceipt<
    Box<ColdCreateReceipt>,
    Box<PreparedCreateReceipt>,
    RetainedPauseReceipt,
    Box<RetainedReviveBatch>,
    Box<ImageUpdateReceipt>,
>;

pub(super) type RetainedRollbackReceipt = SandboxRollbackReceipt<
    Box<CreateRollbackReceipt>,
    Box<RetainedReviveRollback>,
    Box<ImageUpdateRollbackReceipt>,
>;

#[async_trait::async_trait]
impl SandboxOperationEffects for RetainedSandboxEffects {
    type Receipt = RetainedReceipt;
    type RollbackReceipt = RetainedRollbackReceipt;

    fn supports_operation(&self, kind: MajorOpKind) -> bool {
        matches!(
            kind,
            MajorOpKind::ProvisionSandbox
                | MajorOpKind::ClaimPreparedSandbox
                | MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage
        )
    }

    async fn prove_stopped_source(
        &self,
        ctx: &OperationContext,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<RetainedStartupPolicyPredecessor>, PhaseBError> {
        match ctx.lease.op_kind {
            MajorOpKind::ReviveSandbox => {
                self.phase_b_worker()?
                    .prove_stopped_without_revive_launch(&self.store, ctx, current)
                    .await
            }
            MajorOpKind::UpdateSandboxImage => {
                self.image_update
                    .prove_stopped_without_image_update_launch(ctx)
                    .await
            }
            _ => Ok(None),
        }
    }

    async fn qualify_observed_receiver(
        &self,
        ctx: &OperationContext,
    ) -> Result<OperationContext, SandboxStoreError> {
        self.worker()?
            .qualify_retained_receiver(&self.store, ctx)
            .await
    }

    async fn create(
        &self,
        ctx: &OperationContext,
        path: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError> {
        let worker = self.phase_b_worker()?;
        match path {
            CreatePath::Cold => worker
                .execute_cold_create(
                    &self.store,
                    self.managed_credentials.as_deref(),
                    &self.credential_store,
                    ctx,
                )
                .await
                .map(|receipt| RetainedReceipt::ColdCreate(Box::new(receipt))),
            CreatePath::Prepared => {
                let credentials = self
                    .managed_credentials
                    .as_deref()
                    .ok_or(PhaseBError::Fatal)?;
                worker
                    .execute_prepared_create(&self.store, credentials, &self.credential_store, ctx)
                    .await
                    .map(|receipt| RetainedReceipt::PreparedCreate(Box::new(receipt)))
            }
        }
    }

    async fn pause(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.phase_b_worker()?
            .execute_retained_pause(&self.store, ctx)
            .await
            .map(RetainedReceipt::Pause)
    }

    async fn revive(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.phase_b_worker()?
            .execute_retained_revive(
                &self.store,
                ctx,
                self.managed_credentials.as_deref(),
                &self.credential_store,
            )
            .await
            .map(|receipt| RetainedReceipt::Revive(Box::new(receipt)))
    }

    // formal: blocked — Record quiescence for an unpublished source before executing the target. | Store read and ordered provider effects | Pass the presence of the actual recovery receipt to image_quiescence_required and execute the target only once any required quiescence succeeds. | sandbox::worker_tests::native_suspension_tests::nonexecuting_recovery_tests::refused_quiescence_fences_same_runtime_update_and_owner_retry_cannot_replace_its_proof
    async fn update_image(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::image_quiescence_required;

        let (sandbox, _) = self
            .store
            .read_image_update_target(ctx)
            .await
            .map_err(|_| PhaseBError::CustodyLost)?
            .ok_or(PhaseBError::CustodyLost)?;
        let quiescence = sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .map(|state| state.quiescence.is_some());
        if image_quiescence_required(quiescence) {
            self.phase_b_worker()?
                .quiesce_unpublished_runtime(&self.store, ctx, sandbox, SystemTime::now())
                .await?;
        }
        self.image_update
            .execute_target(ctx)
            .await
            .map(|receipt| RetainedReceipt::ImageUpdate(Box::new(receipt)))
    }

    async fn resume_retirement(
        &self,
        _ctx: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        Err(SandboxStoreError::InvalidTransaction(
            "Retirement uses the sealed Sandbox sweep",
        ))
    }

    async fn fence_and_confirm(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
        if ctx.lease.op_kind == MajorOpKind::UpdateSandboxImage {
            return Ok(self
                .image_update
                .fence_and_recover(ctx)
                .await?
                .map(|(proof, receipt)| {
                    (
                        proof,
                        RetainedRollbackReceipt::ImageUpdate(Box::new(receipt)),
                    )
                }));
        }
        if matches!(
            ctx.lease.op_kind,
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
        ) {
            let worker = self.worker()?;
            // A prepared Claim was posted by its preparer: only provider
            // finality for that exact Claim can quiesce it, never the cold proof.
            let captured = if ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox {
                let Some((proof, confirmed)) =
                    worker.fence_prepared_create(&self.store, ctx).await?
                else {
                    return Ok(None);
                };
                worker
                    .capture_prepared_rollback(&self.store, ctx, proof, confirmed)
                    .await?
            } else {
                worker
                    .fence_and_capture_create_rollback(&self.store, ctx)
                    .await?
            };
            return Ok(captured.map(|(proof, receipt)| {
                (proof, RetainedRollbackReceipt::Create(Box::new(receipt)))
            }));
        }
        let Some(sandbox) = self.store.get_sandbox(&ctx.sandbox_id).await? else {
            return Ok(None);
        };
        let worker = self.worker()?;
        let unavailable = |_| {
            SandboxStoreError::Unavailable("retained runtime rollback confirmation failed".into())
        };
        Ok(match ctx.lease.op_kind {
            MajorOpKind::PauseSandbox => worker
                .fence_retained_pause_for_cancellation(&self.store, ctx, &sandbox)
                .await
                .map_err(unavailable)?
                .map(|proof| (proof, RetainedRollbackReceipt::Pause)),
            MajorOpKind::ReviveSandbox => worker
                .fence_retained_revive_for_rollback(&self.store, ctx, &sandbox)
                .await
                .map_err(unavailable)?
                .and_then(|receipt| {
                    receipt
                        .quiescence_proof(ctx)
                        .map(|proof| (proof, RetainedRollbackReceipt::Revive(Box::new(receipt))))
                }),
            _ => None,
        })
    }

    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.commit_phase_c_with(ctx, receipt, None).await
    }

    // formal: blocked — Present the matched rollback receipt and original proof and cause to the corresponding guarded writer. | Async Store and wall clock | sandbox_rollback_receipt selects the receipt after the original clock sample. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::expired_cold_create_uses_exact_local_rollback_authority
    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: Self::RollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let at = layer2_core::now_rfc3339();
        let (store, custody) = (&self.store, &self.credential_store);
        let receipt = sandbox_rollback_receipt(ctx.lease.op_kind, receipt).ok_or(
            SandboxStoreError::InvalidTransaction(
                "rollback receipt does not match the admitted Sandbox operation",
            ),
        )?;
        match receipt {
            RetainedRollbackReceipt::Create(receipt) => {
                constructed(|| store.commit_create_rollback(ctx, proof, cause, *receipt, &at)).await
            }
            RetainedRollbackReceipt::Pause => {
                let worker = self.worker()?;
                constructed(|| {
                    worker.publish_cancelled_retained_pause(store, ctx, proof, cause, &at)
                })
                .await
            }
            RetainedRollbackReceipt::Revive(receipt) => {
                constructed(|| receipt.publish(store, custody, ctx, cause, &at)).await
            }
            RetainedRollbackReceipt::ImageUpdate(receipt) => {
                constructed(|| {
                    self.image_update
                        .commit_rollback(ctx, proof, *receipt, cause)
                })
                .await
            }
        }
    }
}

#[async_trait::async_trait]
impl SandboxOperationEffects for ComposedSandboxEffects {
    type Receipt = RetainedReceipt;
    type RollbackReceipt = RetainedRollbackReceipt;
    fn supports_operation(&self, kind: MajorOpKind) -> bool {
        self.effects.supports_operation(kind)
    }
    async fn prove_stopped_source(
        &self,
        ctx: &OperationContext,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Option<RetainedStartupPolicyPredecessor>, PhaseBError> {
        self.effects.prove_stopped_source(ctx, current).await
    }
    async fn qualify_observed_receiver(
        &self,
        ctx: &OperationContext,
    ) -> Result<OperationContext, SandboxStoreError> {
        self.effects.qualify_observed_receiver(ctx).await
    }
    async fn create(
        &self,
        ctx: &OperationContext,
        path: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError> {
        self.effects.create(ctx, path).await
    }
    async fn pause(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.effects.pause(ctx).await
    }
    async fn revive(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.effects.revive(ctx).await
    }
    async fn update_image(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.effects.update_image(ctx).await
    }
    async fn resume_retirement(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.effects.resume_retirement(ctx).await
    }
    async fn fence_and_confirm(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
        self.effects.fence_and_confirm(ctx).await
    }
    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.effects
            .commit_phase_c_with(ctx, receipt, Some(self.agent_worker.as_ref()))
            .await
    }
    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: Self::RollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.effects
            .commit_phase_r(ctx, proof, receipt, cause)
            .await
    }
}
