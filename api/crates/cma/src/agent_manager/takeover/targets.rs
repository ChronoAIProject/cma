use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use layer2_core::{
    sandbox::{lifecycle::MajorOpKind, Sandbox, SandboxStatus},
    DeterministicKeyTree,
};
use layer3_adapter::{
    owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
    wire::v4::RuntimeIdentity,
    RuntimeHandle,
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
            || *allocation_id != DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str())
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
        let target = Self::from_binding(sandbox, &ctx.lease.owner_member, ctx.owner_epoch)?;
        (target.runtime.generation == ctx.runtime_generation).then_some(target)
    }

    fn from_binding(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        let binding = sandbox.runtime.as_ref()?;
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
        let home_identity = sandbox
            .lifecycle
            .home
            .as_ref()?
            .attachment()?
            .identity()
            .ok()?;
        Some(Self {
            handle: RuntimeHandle::new(&binding.runtime_id),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox.id.to_string(),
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
