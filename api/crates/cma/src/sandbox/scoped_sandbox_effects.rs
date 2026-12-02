//! Connect numbered Sandbox dispatch to the production operation providers.

use std::{
    sync::{Arc, Weak},
    time::{SystemTime, UNIX_EPOCH},
};

use layer2_core::{
    agent_ownership::WorkScope,
    sandbox::{
        lifecycle::{MajorOpKind, OpExecPhase},
        store::{SandboxStore, SandboxStoreError},
        Sandbox,
    },
};
use layer3_adapter::RetainedStartupPolicyPredecessor;

use super::{
    credential::ManagedSandboxCredentials,
    native_image_update::{ImageUpdateReceipt, ImageUpdateRollbackReceipt, NativeImageUpdate},
    worker::{
        credential_rotation::CredentialReceiverProof,
        execution::{CreatePath, SandboxOperationEffects},
        fenced_timeout::{
            Confirmed, ExecError, OperationContext, PhaseBError, QuiescenceProof, QuiescenceTarget,
            RollbackCause,
        },
        lifecycle::native_pause_revive::{
            RetainedPauseReceipt, RetainedReviveBatch, RetainedReviveRollback,
        },
        native_create::{ColdCreateReceipt, CreateRollbackReceipt, PreparedCreateReceipt},
        SandboxReceiverCustody, SandboxWorker,
    },
};
use crate::agent_manager::takeover::SandboxOperationAuthority;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

fn trace_dispatch(ctx: &OperationContext, event: &'static str) {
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
        let authority = self.0.confirm_operation(scope, claim).await?;
        if let Some(SandboxOperationAuthority::Receiver(confirmed)) = &authority {
            let owner = &confirmed.acknowledgement.owner;
            if claim.owner_epoch > 0
                && owner.epoch == claim.owner_epoch
                && owner.instance_id == scope.member_instance_id
                && owner.runtime.sandbox_id == claim.sandbox_id.as_str()
                && tokio::time::Instant::now() < confirmed.valid_until
            {
                trace_dispatch(claim, "custody_confirmed");
            }
        } else if claim.lease.op_kind == MajorOpKind::ProvisionSandbox
            && claim.lease.phase == OpExecPhase::Executing
            && claim.owner_epoch > 0
            && claim.lease.owner_member == scope.member_instance_id
            && matches!(
                &claim.quiescence_target,
                QuiescenceTarget::Allocation {
                    claim: None,
                    controller: None,
                    ..
                }
            )
            && matches!(
                &authority,
                Some(SandboxOperationAuthority::UndispatchedCreate { valid_until })
                    if tokio::time::Instant::now() < *valid_until
            )
        {
            trace_dispatch(claim, "undispatched_create_confirmed");
        }
        Ok(authority)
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

impl RetainedSandboxEffects {
    fn worker(&self) -> Result<Arc<SandboxWorker>, SandboxStoreError> {
        self.worker
            .upgrade()
            .ok_or_else(|| SandboxStoreError::Unavailable("Sandbox worker has drained".into()))
    }
}

pub(super) enum RetainedReceipt {
    ColdCreate(Box<ColdCreateReceipt>),
    PreparedCreate(Box<PreparedCreateReceipt>),
    Pause(RetainedPauseReceipt),
    Revive(Box<RetainedReviveBatch>),
    ImageUpdate(Box<ImageUpdateReceipt>),
}

pub(super) enum RetainedRollbackReceipt {
    Pause,
    Revive(Box<RetainedReviveRollback>),
    ImageUpdate(Box<ImageUpdateRollbackReceipt>),
    Create(Box<CreateRollbackReceipt>),
}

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
    ) -> Result<Option<RetainedStartupPolicyPredecessor>, PhaseBError> {
        match ctx.lease.op_kind {
            MajorOpKind::ReviveSandbox => {
                self.worker()
                    .map_err(|_| PhaseBError::CustodyLost)?
                    .prove_stopped_without_revive_launch(&self.store, ctx)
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

    async fn create(
        &self,
        ctx: &OperationContext,
        path: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError> {
        let worker = self.worker().map_err(|_| PhaseBError::CustodyLost)?;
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
        self.worker()
            .map_err(|_| PhaseBError::CustodyLost)?
            .execute_retained_pause(&self.store, ctx)
            .await
            .map(RetainedReceipt::Pause)
    }

    async fn revive(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.worker()
            .map_err(|_| PhaseBError::CustodyLost)?
            .execute_retained_revive(
                &self.store,
                ctx,
                self.managed_credentials.as_deref(),
                &self.credential_store,
            )
            .await
            .map(|receipt| RetainedReceipt::Revive(Box::new(receipt)))
    }

    async fn update_image(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        let (sandbox, _) = self
            .store
            .read_image_update_target(ctx)
            .await
            .map_err(|_| PhaseBError::CustodyLost)?
            .ok_or(PhaseBError::CustodyLost)?;
        if sandbox
            .lifecycle
            .unpublished_recovery
            .as_ref()
            .is_some_and(|state| state.quiescence.is_none())
        {
            self.worker()
                .map_err(|_| PhaseBError::CustodyLost)?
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
            let Some(proof) = worker.fence_create_allocation(&self.store, ctx).await? else {
                return Ok(None);
            };
            return Ok(worker
                .capture_create_rollback(&self.store, ctx, proof)
                .await?
                .map(|(proof, receipt)| {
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
        let now = SystemTime::now();
        let at = layer2_core::rfc3339_at(now);
        let publication = match (ctx.lease.op_kind, receipt) {
            (MajorOpKind::ProvisionSandbox, RetainedReceipt::ColdCreate(receipt)) => {
                self.store
                    .commit_cold_create(ctx, &self.credential_store, *receipt, &at)
                    .await
            }
            (MajorOpKind::ClaimPreparedSandbox, RetainedReceipt::PreparedCreate(receipt)) => {
                self.store
                    .commit_prepared_create(ctx, &self.credential_store, *receipt, &at)
                    .await
            }
            (MajorOpKind::PauseSandbox, RetainedReceipt::Pause(receipt)) => {
                self.worker()?
                    .publish_admitted_pause(&self.store, ctx, receipt, &at)
                    .await
            }
            (MajorOpKind::ReviveSandbox, RetainedReceipt::Revive(receipt)) => {
                let now_ms = now
                    .duration_since(UNIX_EPOCH)
                    .ok()
                    .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
                    .ok_or(SandboxStoreError::InvalidTransaction(
                        "invalid publication time",
                    ))?;
                receipt.publish(&self.store, ctx, now_ms, &at).await
            }
            (MajorOpKind::UpdateSandboxImage, RetainedReceipt::ImageUpdate(receipt)) => {
                self.image_update.commit_target(ctx, *receipt).await
            }
            _ => Err(SandboxStoreError::InvalidTransaction(
                "receipt does not match the admitted Sandbox operation",
            )),
        };
        if matches!(&publication, Ok(Confirmed::Applied(()))) {
            trace_dispatch(ctx, "terminal_applied");
        }
        publication
    }

    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: Self::RollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let at = layer2_core::now_rfc3339();
        match (ctx.lease.op_kind, receipt) {
            (
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox,
                RetainedRollbackReceipt::Create(receipt),
            ) => {
                self.store
                    .commit_create_rollback(ctx, proof, cause, *receipt, &at)
                    .await
            }
            (MajorOpKind::PauseSandbox, RetainedRollbackReceipt::Pause) => {
                self.worker()?
                    .publish_cancelled_retained_pause(&self.store, ctx, proof, cause, &at)
                    .await
            }
            (MajorOpKind::ReviveSandbox, RetainedRollbackReceipt::Revive(receipt)) => {
                receipt
                    .publish(&self.store, &self.credential_store, ctx, cause, &at)
                    .await
            }
            (MajorOpKind::UpdateSandboxImage, RetainedRollbackReceipt::ImageUpdate(receipt)) => {
                self.image_update
                    .commit_rollback(ctx, proof, *receipt, cause)
                    .await
            }
            _ => Err(SandboxStoreError::InvalidTransaction(
                "rollback receipt does not match the admitted Sandbox operation",
            )),
        }
    }
}
