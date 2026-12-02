use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use layer2_core::{
    sandbox::{
        lifecycle::{MajorOpKind, OpExecPhase},
        RetainedReopenReceipt, RuntimeBinding, Sandbox, SandboxStatus,
    },
    DeterministicKeyTree,
};
use layer3_adapter::{
    owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
    wire::v4::RuntimeIdentity,
    HomeVolumeAttachment, RuntimeHandle,
};

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReceiverTarget {
    pub(crate) handle: RuntimeHandle,
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) member: String,
    pub(crate) epoch: u64,
}

impl ReceiverTarget {
    pub(super) fn active(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        if sandbox.status != SandboxStatus::Active {
            return None;
        }
        Self::from_binding(sandbox, member, epoch)
    }

    pub(super) fn allocated_operation(ctx: &OperationContext, sandbox: &Sandbox) -> Option<Self> {
        let allocation_id = DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str());
        let attachment = Self::allocated_home(ctx, sandbox, &allocation_id)?;
        let binding = sandbox.runtime.as_ref()?;
        if binding.provision_generation != Some(ctx.runtime_generation) {
            return None;
        }
        Self::allocated_receiver(ctx, binding, attachment)
    }

    /// The cold reader has pinned the original dispatch marker and native
    /// attachment on the exact live Create row.
    pub(super) fn cold_native_create(ctx: &OperationContext, sandbox: &Sandbox) -> Option<Self> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
            || sandbox.status != SandboxStatus::Provisioning
            || sandbox.operation_lease() != Some(&ctx.lease)
            || sandbox.id != ctx.sandbox_id
        {
            return None;
        }
        let binding = sandbox.runtime.as_ref()?;
        if binding.provision_generation != Some(ctx.runtime_generation) || !binding.valid_boot_id()
        {
            return None;
        }
        let attachment = sandbox.lifecycle.home.as_ref()?.attachment()?;
        let origin = attachment.receipt.native_authority.as_ref()?;
        let name = origin.claim.sandbox_name.as_deref()?;
        let bound_handle = format!("agent-sandbox:{name}:{}", origin.sandbox_uid);
        if binding.runtime_id != bound_handle {
            return None;
        }
        Self::allocated_receiver(ctx, binding, attachment)
    }

    /// B3 pins the verified boot to the persisted Resume permit. The stopped
    /// source cannot supply receiver authority for a replacement generation.
    pub(super) fn revive_replacement(
        ctx: &OperationContext,
        runtime_id: String,
        boot_id: String,
        home_identity: String,
    ) -> Option<Self> {
        if !Self::matches_revive_replacement(ctx, &runtime_id, &boot_id, &home_identity) {
            return None;
        }
        Some(Self {
            handle: RuntimeHandle::new(runtime_id),
            runtime: RuntimeIdentity {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                boot_id,
                home_identity,
            },
            member: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        })
    }

    pub(super) fn matches_revive_replacement(
        ctx: &OperationContext,
        runtime_id: &str,
        boot_id: &str,
        home_identity: &str,
    ) -> bool {
        if ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || ctx.lease.phase != OpExecPhase::Executing
            || ctx.runtime_generation == 0
            || runtime_id.is_empty()
            || boot_id.is_empty()
            || home_identity.is_empty()
        {
            return false;
        }
        match &ctx.quiescence_target {
            QuiescenceTarget::Allocation { .. } => true,
            QuiescenceTarget::RetainedRuntime {
                runtime_id: source,
                boot_id: old_boot,
                home_identity: home,
            } => source == runtime_id && old_boot != boot_id && home == home_identity,
            QuiescenceTarget::AgentSlot { .. } => false,
        }
    }

    pub(super) fn idle_reopen(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        receipt: &RetainedReopenReceipt,
    ) -> Option<Self> {
        if ctx.lease.op_kind != MajorOpKind::ReviveSandbox
            || sandbox.status != SandboxStatus::Reviving
            || sandbox.operation_lease() != Some(&ctx.lease)
            || receipt.sandbox_id != ctx.sandbox_id
            || receipt.owner != sandbox.owner
            || receipt.accepted.operation_id != ctx.lease.op_id
        {
            return None;
        }
        let attachment = Self::allocated_home(ctx, sandbox, sandbox.id.as_str())?;
        attachment.receipt.native_authority.as_ref()?;
        let target = Self::allocated_receiver(ctx, sandbox.runtime.as_ref()?, attachment)?;
        let admitted = &receipt.proof;
        (target.handle.as_str() == admitted.expected_runtime.runtime_id
            && target.runtime.generation == ctx.runtime_generation
            && admitted.expected_runtime.provision_generation == Some(ctx.runtime_generation)
            && target.runtime.home_identity == admitted.home_identity
            && target.runtime.boot_id == admitted.observed_boot)
            .then_some(target)
    }

    pub(super) fn image_update_original(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeBinding,
        target_generation: u64,
    ) -> Option<Self> {
        if ctx.lease.op_kind != MajorOpKind::UpdateSandboxImage
            || sandbox.status != SandboxStatus::Rotating
            || sandbox.runtime.as_ref() != Some(original)
            || target_generation != ctx.runtime_generation
            || original.provision_generation? >= target_generation
        {
            return None;
        }
        let attachment = Self::allocated_home(ctx, sandbox, sandbox.id.as_str())?;
        attachment.receipt.native_authority.as_ref()?;
        Self::allocated_receiver(ctx, original, attachment)
    }

    /// The B4 dispatcher qualifies the ready boot against this attempt's
    /// durable launch permit. A replacement cannot borrow the old receipt.
    pub(super) fn replacement(
        self,
        ctx: &OperationContext,
        runtime_id: String,
        runtime: RuntimeIdentity,
    ) -> Option<Self> {
        let generation = match ctx.lease.phase {
            OpExecPhase::Executing => ctx.runtime_generation,
            OpExecPhase::FencingRollback => ctx.runtime_generation.checked_add(1)?,
        };
        if self.handle.as_str() != runtime_id
            || self.runtime.sandbox_id != runtime.sandbox_id
            || self.runtime.home_identity != runtime.home_identity
            || self.runtime.boot_id == runtime.boot_id
            || runtime.generation != generation
        {
            return None;
        }
        Some(Self { runtime, ..self })
    }

    fn allocated_receiver(
        ctx: &OperationContext,
        binding: &RuntimeBinding,
        attachment: HomeVolumeAttachment,
    ) -> Option<Self> {
        Self::from_runtime_binding(
            &ctx.sandbox_id,
            binding,
            attachment.identity().ok()?,
            &ctx.lease.owner_member,
            ctx.owner_epoch,
        )
    }

    fn allocated_home(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        expected_allocation_id: &str,
    ) -> Option<HomeVolumeAttachment> {
        let QuiescenceTarget::Allocation {
            allocation_id,
            claim,
            controller,
        } = &ctx.quiescence_target
        else {
            return None;
        };
        if ctx.resource != OperationResource::Sandbox
            || sandbox.id != ctx.sandbox_id
            || allocation_id != expected_allocation_id
            || controller.is_some()
        {
            return None;
        }
        let home = sandbox.lifecycle.home.as_ref()?;
        home.validate(&sandbox.id).ok()?;
        let attachment = home.attachment()?;
        match (
            claim,
            home.native_pool.as_deref(),
            attachment.receipt.native_authority.as_deref(),
        ) {
            (None, None, None) => {}
            (Some(expected), Some(pool), Some(authority))
                if !pool.cleaned && pool.cleanup.is_none() =>
            {
                let stored = pool.claim.as_ref()?;
                if stored.uid != expected.uid
                    || stored.resource_version != expected.resource_version
                    || stored.uid != authority.claim.uid
                    || stored.name != authority.claim.name
                    || stored.request != authority.claim.request
                    || stored.sandbox_name != authority.claim.sandbox_name
                    || (ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox
                        && stored.request.runtime_generation != ctx.runtime_generation)
                {
                    return None;
                }
            }
            _ => return None,
        }
        Some(attachment)
    }

    fn from_binding(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        let binding = sandbox.runtime.as_ref()?;
        let identity = sandbox
            .lifecycle
            .home
            .as_ref()?
            .attachment()?
            .identity()
            .ok()?;
        Self::from_runtime_binding(&sandbox.id, binding, identity, member, epoch)
    }

    fn from_runtime_binding(
        sandbox_id: &layer2_core::SandboxId,
        binding: &RuntimeBinding,
        home_identity: String,
        member: &str,
        epoch: u64,
    ) -> Option<Self> {
        let generation = binding
            .provision_generation
            .filter(|generation| *generation > 0)?;
        let boot_id = binding
            .boot_id
            .as_ref()
            .filter(|boot_id| !boot_id.is_empty())?;
        if binding.runtime_id.is_empty() {
            return None;
        }
        Some(Self {
            handle: RuntimeHandle::new(&binding.runtime_id),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox_id.to_string(),
                generation,
                boot_id: boot_id.clone(),
                home_identity,
            },
            member: member.into(),
            epoch,
        })
    }

    pub(super) fn owner(&self) -> SandboxTransportOwner {
        SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: self.runtime.clone(),
            instance_id: self.member.clone(),
            epoch: self.epoch,
        }
    }

    pub(super) fn retained_operation(ctx: &OperationContext) -> Option<Self> {
        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &ctx.quiescence_target
        else {
            return None;
        };
        (ctx.resource == OperationResource::Sandbox && !runtime_id.is_empty()).then(|| Self {
            handle: RuntimeHandle(runtime_id.clone()),
            runtime: RuntimeIdentity {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                boot_id: boot_id.clone(),
                home_identity: home_identity.clone(),
            },
            member: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        })
    }
}
