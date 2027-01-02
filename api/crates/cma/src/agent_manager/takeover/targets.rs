use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_takeover_original, image_takeover_receiver, image_takeover_recovery,
    image_takeover_source, ImageTakeoverDispatch, ImageTakeoverHome, ImageTakeoverReceiver,
    ImageTakeoverSource,
};
use cma_operation_runner::receiver::{
    image_update_home_eligible, image_update_replacement_generation,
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

#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// attachment on the exact live Create or Create rollback row.
    pub(super) fn cold_native_create(ctx: &OperationContext, sandbox: &Sandbox) -> Option<Self> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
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

    // formal: blocked — Use the exact live admission before resolving the native Home and receiver. | Runner and retained Home boundary | The Runner checks the actual retained binding before the existing Home and receiver reads. | agent_manager::takeover::tests::image_update_qualifies_only_the_admitted_original_boot
    pub(super) fn image_update_original(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeBinding,
        target_generation: u64,
    ) -> Option<Self> {
        if !image_takeover_original(sandbox.runtime.as_ref(), original) {
            return None;
        }
        let attachment = Self::image_update_home(ctx, sandbox, original, target_generation)?;
        Self::allocated_receiver(ctx, original, attachment)
    }

    /// Qualify a replacement named by the admitted launch and its dispatch.
    /// For unpublished recovery, the suspended binding cannot grant its old
    /// receiver, but it still identifies the source of the replacement.
    // formal: blocked — Qualify the admitted dispatch against the original source and exact native Home. | Runner and retained Home boundary | Read unpublished recovery only for the exact suspended binding; derive the original Home identity after source, target generation and address checks. | agent_manager::takeover::tests::image_update_replacement_requires_the_matching_leg_and_a_fresh_boot
    pub(super) fn image_update_replacement(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeBinding,
        target_generation: u64,
        runtime_id: String,
        runtime: RuntimeIdentity,
    ) -> Option<Self> {
        let attachment = Self::image_update_home(ctx, sandbox, original, target_generation)?;
        let source = image_takeover_source(
            sandbox.runtime.as_ref(),
            sandbox.lifecycle.suspended_runtime.as_deref(),
            original,
        );
        let source_matches = match source {
            ImageTakeoverSource::Original => true,
            ImageTakeoverSource::Refused => false,
            ImageTakeoverSource::ReadRecovery => {
                image_takeover_recovery(sandbox.lifecycle.unpublished_recovery.as_ref().and_then(
                    |recovery| {
                        recovery
                            .quiescence
                            .as_ref()
                            .map(|_| recovery.validate_for(sandbox))
                    },
                ))
            }
        };
        let generation = image_update_replacement_generation(ctx.lease.phase, target_generation);
        let dispatch = ImageTakeoverDispatch {
            handle: &runtime_id,
            sandbox: &runtime.sandbox_id,
            home: &runtime.home_identity,
            boot: &runtime.boot_id,
            generation: runtime.generation,
        };
        if !matches!(
            image_takeover_receiver(
                source_matches,
                original,
                sandbox.id.as_str(),
                generation,
                &dispatch,
                ImageTakeoverHome::Unread,
            ),
            ImageTakeoverReceiver::ReadHome,
        ) {
            return None;
        }
        let home = attachment.identity().ok();
        if !matches!(
            image_takeover_receiver(
                source_matches,
                original,
                sandbox.id.as_str(),
                generation,
                &dispatch,
                ImageTakeoverHome::Observed(home.as_deref()),
            ),
            ImageTakeoverReceiver::Grant,
        ) {
            return None;
        }
        Some(Self {
            handle: RuntimeHandle::new(runtime_id),
            runtime,
            member: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        })
    }

    // formal: blocked — Resolve the original native Home under the admitted operation. | Runner and retained Home boundary | Apply the actual operation, status and generation gate before resolving the original attachment and native authority. | agent_manager::takeover::tests::image_update_qualifies_only_the_admitted_original_boot
    fn image_update_home(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeBinding,
        target_generation: u64,
    ) -> Option<HomeVolumeAttachment> {
        if !image_update_home_eligible(
            ctx.lease.op_kind,
            sandbox.status,
            ctx.runtime_generation,
            target_generation,
            original.provision_generation,
        ) {
            return None;
        }
        let attachment = Self::allocated_home(ctx, sandbox, sandbox.id.as_str())?;
        attachment.receipt.native_authority.as_ref()?;
        Some(attachment)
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
        match (claim, attachment.receipt.native_authority.as_deref()) {
            (None, None) if home.native_pool.is_none() => {}
            (Some(expected), Some(authority)) => {
                let stored = home.retained_native_claim()?;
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
