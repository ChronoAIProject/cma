//! Rollback observation for an admitted prepared Create. Its Claim was
//! posted by the preparer, so no cold dispatch proof applies: the provider
//! must prove the original assigned Claim, member and Pods are gone.
use cma_operation_runner::fenced_timeout::create_prepared_rules::{
    prepared_member_index, prepared_parent_runtime_matches, prepared_rollback_matches,
    prepared_rollback_pin, PreparedParentRuntime, PreparedRollbackBinding, PreparedRollbackTarget,
};
use cma_sandbox_ops::worker::prepared_rollback::admitted_member;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::agent_sandbox::NativePoolCleanup;
use layer3_adapter::create_allocation::{
    CreateAllocation, CreateAllocationClaim, CreateAllocationRollback, PreparedClaimRollbackJournal,
};
use layer3_adapter::{AdapterError, RuntimeHandle};

use super::super::fenced_timeout::{
    ExecError, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
};
use super::super::native_create::prepared_binding;
use super::super::SandboxWorker;
use crate::store::MongoSandboxStore;

/// Custody of the cleanup checkpoint, bound to the one provider request it
/// was issued for and to the current placement.
pub(super) struct PreparedCleanupJournal {
    pub(super) store: MongoSandboxStore,
    pub(super) ctx: OperationContext,
    pub(super) rollback: CreateAllocationRollback,
}

fn custody_lost() -> AdapterError {
    AdapterError::Unavailable("prepared Create rollback custody changed".into())
}

impl PreparedCleanupJournal {
    fn confirm(&self, rollback: &CreateAllocationRollback) -> layer3_adapter::Result<()> {
        if *rollback != self.rollback
            || super::super::require_sandbox_provider_placement(&self.ctx).is_err()
        {
            return Err(custody_lost());
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl PreparedClaimRollbackJournal for PreparedCleanupJournal {
    async fn prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
    ) -> layer3_adapter::Result<Option<NativePoolCleanup>> {
        self.confirm(rollback)?;
        self.store
            .prepared_claim_cleanup(&self.ctx)
            .await
            .map_err(|_| custody_lost())?
            .ok_or_else(custody_lost)
    }

    async fn checkpoint_prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        prior: Option<&NativePoolCleanup>,
        next: &NativePoolCleanup,
    ) -> layer3_adapter::Result<()> {
        self.confirm(rollback)?;
        if !self
            .store
            .checkpoint_prepared_claim_cleanup(&self.ctx, prior, next)
            .await
            .map_err(|_| custody_lost())?
        {
            return Err(custody_lost());
        }
        self.confirm(rollback)
    }
}

/// The provider request for exactly the admitted prepared identity: target
/// allocation, assigned Claim UID and version, bound runtime and generation.
fn prepared_rollback(ctx: &OperationContext, parent: &Sandbox) -> Option<CreateAllocationRollback> {
    let (allocation_id, version) = prepared_rollback_pin(&ctx.quiescence_target)?;
    let binding = parent.runtime.as_ref()?;
    let claim = parent.lifecycle.home.as_deref()?.retained_native_claim()?;
    if !prepared_rollback_matches(
        PreparedRollbackTarget {
            kind: ctx.lease.op_kind,
            sandbox: ctx.sandbox_id.as_str(),
            allocation: allocation_id,
            claim_uid: &version.uid,
            claim_version: &version.resource_version,
            generation: ctx.runtime_generation,
        },
        PreparedRollbackBinding {
            parent: parent.id.as_str(),
            allocation: &DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
            claim_uid: &claim.uid,
            claim_version: &claim.resource_version,
            claim_generation: claim.request.runtime_generation,
            runtime_generation: binding.provision_generation,
            boot: binding.boot_id.as_deref(),
        },
    ) {
        return None;
    }
    Some(CreateAllocationRollback {
        allocation: CreateAllocation {
            sandbox_id: ctx.sandbox_id.to_string(),
            allocation_id: allocation_id.to_owned(),
            operation_id: ctx.lease.op_id.clone(),
            originating_fence: ctx.lease.originating_fence(),
            runtime_generation: ctx.runtime_generation,
        },
        owner_member: ctx.lease.owner_member.clone(),
        owner_epoch: ctx.owner_epoch,
        write_fence: ctx.lease.op_fence,
        action_key: ctx.quiescence_key().to_string(),
        original_runtime: Some(RuntimeHandle(binding.runtime_id.clone())),
        native_claim: Some(Box::new(CreateAllocationClaim {
            request: claim.request.clone(),
            recorded: Some(claim.clone()),
        })),
    })
}

impl SandboxWorker {
    /// Absent, pending or mismatched provider evidence keeps the operation
    /// fenced; only matching compute finality for the original Claim, with
    /// the same admitted parent and preparation reread afterwards, confirms.
    pub(crate) async fn fence_prepared_create(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, NativePoolCleanup)>, ExecError> {
        if super::super::require_sandbox_provider_placement(ctx).is_err() {
            return Ok(None);
        }
        let Some((parent, lineage, _)) = store.read_prepared_rollback(ctx).await? else {
            return Ok(None);
        };
        let (Some(rollback), Some(member)) =
            (prepared_rollback(ctx, &parent), admitted_member(&parent))
        else {
            return Ok(None);
        };
        let home = parent
            .lifecycle
            .home
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let unavailable =
            |_| SandboxStoreError::Unavailable("Create provider finality is unavailable".into());
        let Some(pools) = self
            .dependencies
            .adapter
            .native_pools_for_home(&home.request)
            .map_err(unavailable)?
        else {
            return Ok(None);
        };
        let journal = PreparedCleanupJournal {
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
            return Ok(None);
        };
        if super::super::require_sandbox_provider_placement(ctx).is_err() {
            return Ok(None);
        }
        // After the final observation: the same admitted parent, preparation
        // and exactly the checkpoint the provider proved.
        let Some((current, held, checkpoint)) = store.read_prepared_rollback(ctx).await? else {
            return Ok(None);
        };
        if !prepared_parent_runtime_matches(
            PreparedParentRuntime {
                revision: parent.revision,
                runtime: parent.runtime.as_ref().map(prepared_binding),
            },
            PreparedParentRuntime {
                revision: current.revision,
                runtime: current.runtime.as_ref().map(prepared_binding),
            },
        ) || current.lifecycle.home != parent.lifecycle.home
            || held != lineage
            || checkpoint.as_ref() != Some(&confirmed)
        {
            return Ok(None);
        }
        let members: Vec<_> = confirmed
            .members
            .iter()
            .map(|seen| (seen.name.as_str(), seen.uid.as_str()))
            .collect();
        if prepared_member_index((member.name.as_str(), member.uid.as_str()), &members).is_none() {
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
            .map(|proof| Some((proof, confirmed)))
            .ok_or(ExecError::MismatchedProof)
    }
}
