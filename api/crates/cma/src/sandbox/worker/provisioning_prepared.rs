//! Rollback observation for an admitted prepared Create. Its Claim was
//! posted by the preparer, so no cold dispatch proof applies: the provider
//! must prove the original assigned Claim, member and Pods are gone.
use cma_operation_runner::fenced_timeout::create_prepared_rules::{
    prepared_journal_request_matches, prepared_rollback_checkpoint_matches,
    PreparedCleanupCheckpoint, PreparedJournalClaim, PreparedJournalRequest,
    prepared_member_assignment, prepared_rollback_matches,
    prepared_rollback_pin, PreparedRollbackBinding, PreparedRollbackTarget,
};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer2_core::DeterministicKeyTree;
use layer3_adapter::agent_sandbox::{
    retained_native_claim_fields, retained_native_cleanup_observation, retained_native_request_fields,
    ClaimField, NativePoolClaim,
    NativePoolClaimRequest, NativePoolCleanup, NativePoolMember,
};
use layer3_adapter::create_allocation::{
    CreateAllocation, CreateAllocationClaim, CreateAllocationRollback, PreparedClaimRollbackJournal,
};
use layer3_adapter::{AdapterError, RuntimeHandle};

use super::super::fenced_timeout::{
    ExecError, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget,
};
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

struct PreparedClaimFields<'a> {
    request: Vec<ClaimField<'a>>,
    recorded: Option<Vec<ClaimField<'a>>>,
}

impl<'a> PreparedClaimFields<'a> {
    fn from_records(request: &'a NativePoolClaimRequest, recorded: Option<&'a NativePoolClaim>) -> Self {
        Self {
            request: retained_native_request_fields(request),
            recorded: recorded.map(retained_native_claim_fields),
        }
    }

    fn borrowed(&self) -> PreparedJournalClaim<'_> {
        PreparedJournalClaim {
            request: self.request.as_slice(),
            recorded: self.recorded.as_deref(),
        }
    }
}

fn journal_request<'a>(
    rollback: &'a CreateAllocationRollback,
    native: Option<PreparedJournalClaim<'a>>,
) -> PreparedJournalRequest<'a> {
    PreparedJournalRequest {
        sandbox: &rollback.allocation.sandbox_id,
        allocation: &rollback.allocation.allocation_id,
        operation: &rollback.allocation.operation_id,
        origin_fence: rollback.allocation.originating_fence,
        generation: rollback.allocation.runtime_generation,
        holder: &rollback.owner_member,
        owner_epoch: rollback.owner_epoch,
        write_fence: rollback.write_fence,
        action_key: &rollback.action_key,
        runtime: rollback.original_runtime.as_ref().map(|runtime| runtime.0.as_str()),
        native_claim: native,
    }
}

fn exact_journal_request(
    expected: &CreateAllocationRollback,
    callback: &CreateAllocationRollback,
) -> bool {
    let expected_fields = expected.native_claim.as_deref().map(|claim| {
        PreparedClaimFields::from_records(&claim.request, claim.recorded.as_ref())
    });
    let callback_fields = callback.native_claim.as_deref().map(|claim| {
        PreparedClaimFields::from_records(&claim.request, claim.recorded.as_ref())
    });
    prepared_journal_request_matches(
        journal_request(expected, expected_fields.as_ref().map(PreparedClaimFields::borrowed)),
        journal_request(callback, callback_fields.as_ref().map(PreparedClaimFields::borrowed)),
    )
}

fn exact_rollback_checkpoint(
    proved: &NativePoolCleanup,
    stored: Option<&NativePoolCleanup>,
    admitted: &NativePoolMember,
) -> bool {
    let proved = retained_native_cleanup_observation(proved);
    let stored = stored.map(retained_native_cleanup_observation);
    let proved = proved.as_view();
    prepared_rollback_checkpoint_matches(
        PreparedCleanupCheckpoint {
            authority: PreparedJournalClaim { request: proved.request, recorded: proved.recorded },
            members: proved.members,
        },
        stored.as_ref().map(|stored| {
            let stored = stored.as_view();
            PreparedCleanupCheckpoint {
                authority: PreparedJournalClaim { request: stored.request, recorded: stored.recorded },
                members: stored.members,
            }
        }),
        admitted,
    )
}

impl PreparedCleanupJournal {
    async fn read_checkpoint(&self) -> layer3_adapter::Result<Option<NativePoolCleanup>> {
        self.store
            .prepared_claim_cleanup(&self.ctx)
            .await
            .map_err(|_| custody_lost())?
            .ok_or_else(custody_lost)
    }

    async fn write_checkpoint(
        &self,
        prior: Option<&NativePoolCleanup>,
        next: &NativePoolCleanup,
    ) -> layer3_adapter::Result<()> {
        if !self
            .store
            .checkpoint_prepared_claim_cleanup(&self.ctx, prior, next)
            .await
            .map_err(|_| custody_lost())?
        {
            return Err(custody_lost());
        }
        Ok(())
    }
}

struct PreparedEngineCleanupJournal<'a>(&'a PreparedCleanupJournal);

impl PreparedEngineCleanupJournal<'_> {
    fn confirm(&self, callback: &CreateAllocationRollback) -> layer3_adapter::Result<()> {
        if !exact_journal_request(&self.0.rollback, callback) {
            return Err(custody_lost());
        }
        super::super::require_sandbox_provider_placement(&self.0.ctx).map_err(|_| custody_lost())
    }
}

#[async_trait::async_trait]
impl PreparedClaimRollbackJournal for PreparedEngineCleanupJournal<'_> {
    async fn prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
    ) -> layer3_adapter::Result<Option<NativePoolCleanup>> {
        self.confirm(rollback)?;
        self.0.read_checkpoint().await
    }

    async fn checkpoint_prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        prior: Option<&NativePoolCleanup>,
        next: &NativePoolCleanup,
    ) -> layer3_adapter::Result<()> {
        self.confirm(rollback)?;
        self.0.write_checkpoint(prior, next).await?;
        self.confirm(rollback)
    }
}

#[async_trait::async_trait]
impl PreparedClaimRollbackJournal for PreparedCleanupJournal {
    async fn prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
    ) -> layer3_adapter::Result<Option<NativePoolCleanup>> {
        self.confirm(rollback)?;
        self.read_checkpoint().await
    }

    async fn checkpoint_prepared_cleanup(
        &self,
        rollback: &CreateAllocationRollback,
        prior: Option<&NativePoolCleanup>,
        next: &NativePoolCleanup,
    ) -> layer3_adapter::Result<()> {
        self.confirm(rollback)?;
        self.write_checkpoint(prior, next).await?;
        self.confirm(rollback)
    }
}

/// The provider request for exactly the admitted prepared identity: target
/// allocation, assigned Claim UID and version, bound runtime and generation.
fn prepared_rollback(ctx: &OperationContext, parent: &Sandbox) -> Option<CreateAllocationRollback> {
    let QuiescenceTarget::Allocation {
        allocation_id,
        claim: Some(version),
        controller: None,
    } = &ctx.quiescence_target
    else {
        return None;
    };
    let binding = parent.runtime.as_ref()?;
    let claim = parent.lifecycle.home.as_deref()?.retained_native_claim()?;
    if ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
        || ctx.sandbox_id != parent.id
        || *allocation_id != DeterministicKeyTree::runtime_allocation_name(parent.id.as_str())
        || claim.uid != version.uid
        || claim.resource_version != version.resource_version
        || claim.request.runtime_generation != ctx.runtime_generation
        || binding.provision_generation != Some(ctx.runtime_generation)
        || binding.boot_id.is_none()
    {
        return None;
    }
    Some(build_prepared_rollback(ctx, allocation_id, binding, claim))
}

fn build_prepared_rollback(
    ctx: &OperationContext,
    allocation_id: &str,
    binding: &layer2_core::sandbox::RuntimeBinding,
    claim: &layer3_adapter::agent_sandbox::NativePoolClaim,
) -> CreateAllocationRollback {
CreateAllocationRollback {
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
    }
}

/// The admitted member from the qualified prepared Home: its native origin
/// must name exactly the assigned Claim and the bound member.
fn admitted_member(parent: &Sandbox) -> Option<NativePoolMember> {
    let home = parent.lifecycle.home.as_deref()?;
    let claim = home.retained_native_claim()?;
    let origin = home.receipt.as_ref()?.native_authority.as_deref()?;
    let name = claim.sandbox_name.clone()?;
    if origin.claim.uid != claim.uid
        || origin.claim.name != claim.name
        || origin.claim.sandbox_name.as_ref() != Some(&name)
    {
        return None;
    }
    Some(NativePoolMember::new(
        name,
        origin.sandbox_uid.clone(),
        Some(origin.pvc_uid.clone()),
    ))
}

fn prepared_rollback_engine(ctx: &OperationContext, parent: &Sandbox) -> Option<CreateAllocationRollback> {
    let (allocation_id, version) = prepared_rollback_pin(&ctx.quiescence_target)?;
    let binding = parent.runtime.as_ref()?;
    let claim = parent.lifecycle.home.as_deref()?.retained_native_claim()?;
    let expected_allocation = DeterministicKeyTree::runtime_allocation_name(parent.id.as_str());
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
            allocation: &expected_allocation,
            claim_uid: &claim.uid,
            claim_version: &claim.resource_version,
            claim_generation: claim.request.runtime_generation,
            runtime_generation: binding.provision_generation,
            boot: binding.boot_id.as_deref(),
        },
    ) {
        return None;
    }
    Some(build_prepared_rollback(ctx, allocation_id, binding, claim))
}

fn admitted_member_engine(parent: &Sandbox) -> Option<NativePoolMember> {
    let home = parent.lifecycle.home.as_deref()?;
    let claim = home.retained_native_claim()?;
    let origin = home.receipt.as_ref()?.native_authority.as_deref()?;
    let name = prepared_member_assignment(
        (&claim.name, &claim.uid, claim.sandbox_name.as_deref()),
        (
            &origin.claim.name,
            &origin.claim.uid,
            origin.claim.sandbox_name.as_deref(),
        ),
    )?;
    Some(NativePoolMember::new(
        name.to_owned(),
        origin.sandbox_uid.clone(),
        Some(origin.pvc_uid.clone()),
    ))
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
        let engine = self.prepared_create_engine_enabled();
        let (rollback, member) = if engine {
            (prepared_rollback_engine(ctx, &parent), admitted_member_engine(&parent))
        } else {
            (prepared_rollback(ctx, &parent), admitted_member(&parent))
        };
        let (Some(rollback), Some(member)) = (rollback, member) else {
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
        let engine_journal = PreparedEngineCleanupJournal(&journal);
        let journal: &dyn PreparedClaimRollbackJournal = if engine {
            &engine_journal
        } else {
            &journal
        };
        let finality = pools
            .finalize_prepared_claim(&rollback, &member, journal)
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
        let same_lineage = if engine {
            layer2_core::sandbox::prepared_rollback_lineage_matches(
                &parent,
                &current,
                lineage.retained(),
                held.retained(),
            )
        } else {
            current.revision == parent.revision
                && current.runtime == parent.runtime
                && current.lifecycle.home == parent.lifecycle.home
                && held == lineage
        };
        if !same_lineage
        {
            return Ok(None);
        }
        let checkpoint_matches = if engine {
            exact_rollback_checkpoint(&confirmed, checkpoint.as_ref(), &member)
        } else {
            checkpoint.as_ref() == Some(&confirmed)
                && confirmed.members.iter().any(|seen| seen.name == member.name && seen.uid == member.uid)
        };
        if !checkpoint_matches {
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
