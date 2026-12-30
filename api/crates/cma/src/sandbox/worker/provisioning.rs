//! Rollback observations for an admitted Sandbox create.

use std::sync::Arc;

use cma_operation_runner::fenced_timeout::provision_sandbox::{
    fence_provision_allocation, ProvisionRollbackPort,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_home_inventory, ProvisionHomeSelection,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::create_allocation::{
    AllocationResource, AllocationRollbackJournal, CreateAllocationClaim, CreateAllocationRollback,
};

#[path = "provisioning_prepared.rs"]
mod prepared;

use super::fenced_timeout::{
    constructed, ExecError, OperationContext, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof,
};
use super::native_create::{CreateRollbackReceipt, RollbackHome};
use super::SandboxWorker;
use crate::store::{
    warm_pools_v2::adapter_contract::DetachedHomeAuthority, MongoSandboxStore, V2ClaimGuardRollback,
};

struct ProvisionRollbackEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
}

impl ProvisionRollbackPort for ProvisionRollbackEffects<'_> {
    type Detached = (Sandbox, DetachedHomeAuthority, Option<NativePoolCleanup>);
    type Guard = V2ClaimGuardRollback;
    type Error = ExecError;

    async fn journaled(&self) -> Result<bool, ExecError> {
        Ok(self.store.has_journaled_cold_allocation(self.ctx).await?)
    }

    async fn detached(&self) -> Result<Option<Self::Detached>, ExecError> {
        Ok(self
            .store
            .read_detached_v2_create_rollback(self.ctx)
            .await?)
    }

    async fn guard(&self) -> Result<Option<Self::Guard>, ExecError> {
        Ok(self
            .store
            .read_v2_claim_guard_for_rollback(self.ctx)
            .await?)
    }

    async fn confirm_local(&self) -> Result<bool, ExecError> {
        Ok(self
            .store
            .confirm_undispatched_create_rollback(self.ctx)
            .await?)
    }

    fn placement_current(&self) -> bool {
        super::require_sandbox_provider_placement(self.ctx).is_ok()
    }

    async fn confirm_unsent(&self) -> Result<bool, ExecError> {
        Ok(self.store.confirm_unsent_journaled_create(self.ctx).await?)
    }

    async fn fence_detached(
        &self,
        (parent, detached, _): Self::Detached,
    ) -> Result<bool, ExecError> {
        self.worker
            .fence_detached_v2_create(self.store, self.ctx, &parent, &detached)
            .await
    }

    async fn fence_guard(&self, guard: Self::Guard) -> Result<bool, ExecError> {
        Ok(self
            .store
            .fence_v2_claim_guard_rollback(self.ctx, &guard)
            .await?)
    }

    async fn fence_provider(&self) -> Result<bool, ExecError> {
        let Some((parent, _)) = self.store.read_rollback_create(self.ctx).await? else {
            return Ok(false);
        };
        let (rollback, journal) = provider_rollback(self.store, self.ctx, &parent)?;
        let finality = self
            .worker
            .dependencies
            .adapter
            .finalize_create_allocation(&rollback, journal.as_ref())
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("Create provider finality is unavailable".into())
            })?;
        Ok(finality.is_some_and(|proof| proof.matches(&rollback)))
    }
}

impl SandboxWorker {
    /// A cold create can complete rollback locally if R1 closed dispatch
    /// before a provider request was possible.
    pub(crate) async fn fence_create_allocation(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<Option<QuiescenceProof>, ExecError> {
        let effects = ProvisionRollbackEffects {
            worker: self,
            store,
            ctx,
        };
        if !constructed(|| fence_provision_allocation(&effects, ctx.lease.op_kind)).await? {
            return Ok(None);
        }
        let evidence = QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().to_string(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: 0,
        };
        QuiescenceProof::confirm(ctx, evidence)
            .map(Some)
            .ok_or(ExecError::MismatchedProof)
    }

    async fn fence_detached_v2_create(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        parent: &layer2_core::sandbox::Sandbox,
        detached: &crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority,
    ) -> Result<bool, ExecError> {
        let Some(origin) = detached.home_receipt.native_authority.as_deref() else {
            return Ok(false);
        };
        let claim = &origin.claim;
        let member = layer3_adapter::agent_sandbox::NativePoolMember::new(
            detached.sandbox_name.clone(),
            detached.sandbox_uid.clone(),
            Some(detached.pvc_uid.clone()),
        );
        let rollback = CreateAllocationRollback {
            allocation: layer3_adapter::create_allocation::CreateAllocation {
                sandbox_id: ctx.sandbox_id.to_string(),
                allocation_id: layer2_core::DeterministicKeyTree::runtime_allocation_name(
                    parent.id.as_str(),
                ),
                operation_id: ctx.lease.op_id.clone(),
                originating_fence: ctx.lease.originating_fence(),
                runtime_generation: ctx.runtime_generation,
            },
            owner_member: ctx.lease.owner_member.clone(),
            owner_epoch: ctx.owner_epoch,
            write_fence: ctx.lease.op_fence,
            action_key: ctx.quiescence_key().to_string(),
            original_runtime: Some(layer3_adapter::RuntimeHandle(format!(
                "agent-sandbox:{}:{}",
                detached.sandbox_name, detached.sandbox_uid
            ))),
            native_claim: Some(Box::new(CreateAllocationClaim {
                request: claim.request.clone(),
                recorded: Some(claim.clone()),
            })),
        };
        let unavailable =
            |_| SandboxStoreError::Unavailable("Create provider finality is unavailable".into());
        let Some(pools) = self
            .dependencies
            .adapter
            .native_pools_for_home(&detached.home_attachment.request)
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        let journal = prepared::PreparedCleanupJournal {
            store: store.clone(),
            ctx: ctx.clone(),
            rollback: rollback.clone(),
        };
        let finality = pools
            .finalize_prepared_claim(&rollback, &member, &journal)
            .await
            .map_err(unavailable)?;
        let Some(confirmed) = finality
            .filter(|proof| proof.matches(&rollback))
            .and_then(|proof| proof.claim_cleanup().cloned())
        else {
            return Ok(false);
        };
        if super::require_sandbox_provider_placement(ctx).is_err() {
            return Ok(false);
        }
        let Some((current, held, checkpoint)) = store.read_detached_v2_create_rollback(ctx).await?
        else {
            return Ok(false);
        };
        Ok(current.revision == parent.revision
            && held == *detached
            && checkpoint.as_ref() == Some(&confirmed)
            && confirmed
                .members
                .iter()
                .any(|seen| seen.name == member.name && seen.uid == member.uid))
    }

    /// Qualify the storage allocation after the provider has fenced compute.
    /// A lost home-prepare reply is recoverable from the original storage scope.
    pub(crate) async fn capture_create_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        self.capture_rollback(store, ctx, proof, None).await
    }

    /// A prepared rollback carries exactly the checkpoint its provider proved.
    pub(crate) async fn capture_prepared_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        confirmed: NativePoolCleanup,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        self.capture_rollback(store, ctx, proof, Some(confirmed))
            .await
    }

    async fn capture_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        confirmed: Option<NativePoolCleanup>,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        if !proof.matches(ctx) {
            return Err(ExecError::MismatchedProof);
        }
        let Some((parent, home_dispatched)) = store.read_rollback_create(ctx).await? else {
            return Ok(None);
        };
        let detached_v2 = if ctx.lease.op_kind == MajorOpKind::ProvisionSandbox {
            store.read_detached_v2_create_rollback(ctx).await?
        } else {
            None
        };
        let (detached_home, detached_cleanup) = match detached_v2 {
            Some((detached_parent, detached, Some(confirmed))) => {
                if detached_parent.revision != parent.revision
                    || detached
                        .home_receipt
                        .native_authority
                        .as_deref()
                        .is_none_or(|origin| {
                            confirmed.claim.as_ref() != Some(&origin.claim)
                                || !confirmed.members.iter().any(|m| {
                                    m.name == detached.sandbox_name && m.uid == origin.sandbox_uid
                                })
                        })
                {
                    return Ok(None);
                }
                (Some(detached), Some(confirmed))
            }
            Some(_) => return Ok(None),
            None => (None, None),
        };
        let mut observed_home = None;
        if detached_home.is_none() {
            if let Some(home) = parent.lifecycle.home.as_deref().filter(|home| {
                home_dispatched
                    && !home.released
                    && home.native_pool.is_none()
                    && home.receipt.is_none()
            }) {
                let volume = self.dependencies.adapter.home_volumes().ok_or_else(|| {
                    SandboxStoreError::Unavailable("original home authority is unavailable".into())
                })?;
                if home
                    .request
                    .scope
                    .as_ref()
                    .is_none_or(|scope| !volume.accepts_scope(scope))
                {
                    return Err(SandboxStoreError::Conflict.into());
                }
                let mut inventory = volume
                    .inventory()
                    .await
                    .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
                let selected = {
                    let rows: Vec<_> = inventory
                        .iter()
                        .map(|attachment| {
                            (
                                attachment.request.sandbox_id.as_str(),
                                attachment.request.volume_id.as_str(),
                            )
                        })
                        .collect();
                    let target = (
                        home.request.sandbox_id.as_str(),
                        home.request.volume_id.as_str(),
                    );
                    provision_home_inventory(target, &rows)
                };
                observed_home = Some(match selected {
                    ProvisionHomeSelection::Unique(index) => {
                        let attachment = inventory.swap_remove(index);
                        if attachment.request != home.request {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        attachment
                            .receipt
                            .validate_for(&home.request)
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        RollbackHome::Observed(Box::new(attachment.receipt))
                    }
                    ProvisionHomeSelection::Duplicate => {
                        return Err(SandboxStoreError::Conflict.into())
                    }
                    ProvisionHomeSelection::Missing => {
                        drop(inventory);
                        if !store.expired_unbound_home(ctx, &home.request).await? {
                            return Ok(None);
                        }
                        RollbackHome::Outstanding
                    }
                });
            }
        }
        let claim_cleanup = if let Some(confirmed) = detached_cleanup {
            Some(confirmed)
        } else if ctx.lease.op_kind == MajorOpKind::ProvisionSandbox
            && parent
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.native_pool.is_some())
            && store.has_journaled_cold_allocation(ctx).await?
        {
            let (rollback, journal) = provider_rollback(store, ctx, &parent)?;
            journal
                .fenced_post(&rollback, AllocationResource::Claim)
                .await
                .map_err(|_| {
                    SandboxStoreError::Unavailable(
                        "Create Claim cleanup journal is unavailable".into(),
                    )
                })?
                .and_then(|record| record.claim_cleanup)
        } else if ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox {
            // Exactly the checkpoint the provider proved; the terminal
            // requalifies the same value in its transaction.
            let confirmed = confirmed.ok_or(SandboxStoreError::Conflict)?;
            let recorded = store.prepared_claim_cleanup(ctx).await?.flatten();
            if recorded.as_ref() != Some(&confirmed) {
                return Ok(None);
            }
            Some(confirmed)
        } else {
            None
        };
        let startup = if ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox {
            Some(store.read_rollback_startup(&parent).await?)
        } else {
            None
        };
        Ok(Some((
            proof,
            CreateRollbackReceipt {
                parent,
                startup,
                observed_home,
                detached_home,
                claim_cleanup,
            },
        )))
    }
}

fn provider_rollback(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &layer2_core::sandbox::Sandbox,
) -> Result<(CreateAllocationRollback, Arc<dyn AllocationRollbackJournal>), SandboxStoreError> {
    let (allocation, journal) = store
        .create_allocation_journal(ctx)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let rollback = CreateAllocationRollback {
        allocation,
        owner_member: ctx.lease.owner_member.clone(),
        owner_epoch: ctx.owner_epoch,
        write_fence: ctx.lease.op_fence,
        action_key: ctx.quiescence_key().to_string(),
        original_runtime: parent
            .runtime
            .as_ref()
            .map(|runtime| layer3_adapter::RuntimeHandle(runtime.runtime_id.clone())),
        native_claim: parent.lifecycle.home.as_ref().and_then(|home| {
            if let Some(native) = &home.native_pool {
                Some(Box::new(CreateAllocationClaim {
                    request: native.request.clone(),
                    recorded: native.claim.clone(),
                }))
            } else {
                home.retained_native_claim().map(|claim| {
                    Box::new(CreateAllocationClaim {
                        request: claim.request.clone(),
                        recorded: Some(claim.clone()),
                    })
                })
            }
        }),
    };
    Ok((rollback, journal))
}

#[cfg(test)]
use super::support::{adapter_failure, dependency_failure, runtime};
#[cfg(test)]
use layer2_core::{
    rfc3339_at,
    sandbox::{lifecycle::OpExecPhase, SandboxStatus},
    SandboxId,
};
#[cfg(test)]
use std::time::{Duration, SystemTime};

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) async fn create_fixture_profile_workspace(
        &self,
        id: &SandboxId,
        index: u16,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let sandbox = self
            .dependencies
            .store
            .claim_sandbox_work(
                id,
                &self.config.holder,
                rfc3339_at(now),
                rfc3339_at(now + Duration::from_secs(60)),
            )
            .await?
            .ok_or(SandboxStoreError::Conflict)?;
        let Some(runtime) = runtime(&sandbox) else {
            return Err(SandboxStoreError::Corrupt(
                "incomplete profile Workspace claim".into(),
            ));
        };
        let Some(profile) = sandbox
            .profile
            .content
            .workspace_profiles
            .get(usize::from(index))
        else {
            return Err(SandboxStoreError::Corrupt(
                "incomplete profile Workspace claim".into(),
            ));
        };
        let lease = sandbox
            .operation_lease()
            .filter(|lease| {
                sandbox.status == SandboxStatus::Provisioning
                    && lease.op_kind == MajorOpKind::ProvisionSandbox
                    && lease.phase == OpExecPhase::Executing
                    && lease.owner_member == self.config.holder
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let operation_id = lease
            .effect_keys(sandbox.id.as_str())
            .supervisor_operation_key(&format!("create-profile-workspace-{index}"));
        if self.dependencies.workspaces.requires_runtime_adoption() {
            if let Err(error) = crate::sandbox::runtime_attachment::adopt_bound_runtime(
                self.dependencies.adapter.as_ref(),
                &sandbox,
                &self.config.deployment_id,
            )
            .await
            {
                return self
                    .handle_failure(sandbox, adapter_failure(error), now)
                    .await;
            }
        }
        if let Err(error) = self
            .dependencies
            .workspaces
            .create_profile_workspace(&sandbox, &runtime, profile, index, operation_id.as_str())
            .await
        {
            if matches!(
                sandbox.origin,
                layer2_core::sandbox::SandboxOrigin::Lifecycle { .. }
            ) && self
                .dependencies
                .store
                .get_sandbox(&sandbox.id)
                .await?
                .is_some_and(|current| {
                    current.owner == sandbox.owner
                        && current.origin == sandbox.origin
                        && matches!(
                            current.status,
                            SandboxStatus::Retiring | SandboxStatus::Retired
                        )
                })
            {
                // Workspace failure can atomically advance this same parent to retirement.
                return Ok(());
            }
            return self
                .handle_failure(sandbox, dependency_failure(error), now)
                .await;
        }
        Ok(())
    }
}
