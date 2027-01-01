use super::{
    active_image_update_source_matches, active_receiver_parent, allocated_home_route,
    allocated_receiver_home_matches, anchored_receiver_generation_matches,
    cold_binding_names_receiver, cold_native_handle_matches, cold_receiver_parent_matches,
    idle_reopen_binding_matches,
    idle_reopen_receipt_matches, image_update_home_eligible, image_update_replacement_generation,
    image_update_replacement_ids_match, image_update_replacement_receipt_matches,
    matches_revive_replacement, receiver_native_claim_matches, receiver_runtime_binding,
    replacement_source_matches,
    retained_sandbox_receiver, same_runtime_binding, AllocatedHomeRoute, NativeClaimHomeMode,
    NativeClaimHomePolicy, NativeClaimPolicies, NativeClaimRequestIds, ReceiverClaimIdentity,
    ReceiverIdentity, ReceiverNativeClaim, ReceiverTargetIdentity,
};
use crate::fenced_timeout::{OperationContext, QuiescenceTarget};
use cma_runtime_wire::{
    owner_protocol::{SandboxOwnerToken, SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
    runtime::RuntimeHandle,
    wire::v4::RuntimeIdentity,
};
use layer3_adapter::{
    agent_sandbox::{NativePoolClaim, NativePoolClaimRequest},
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeScope,
};
use cma_sandbox_domain::{
    lease::ActiveOpLease, runtime_binding::RuntimeBinding, status::SandboxStatus,
};
use cma_types::{DeterministicKeyTree, SandboxId};

/// Borrowed identity and binding fields of one persisted Sandbox.
pub struct ReceiverParentRecord<'a> {
    pub id: &'a SandboxId,
    pub owner: &'a str,
    pub status: SandboxStatus,
    pub lease: Option<&'a ActiveOpLease>,
    pub runtime: Option<&'a RuntimeBinding>,
    pub suspended_runtime: Option<&'a RuntimeBinding>,
}

/// Borrowed retained Reopen receipt coordinates from one Store observation.
pub struct ReceiverReopenReceipt<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a str,
    pub operation_id: &'a str,
    pub binding: &'a RuntimeBinding,
    pub home: &'a str,
    pub boot: &'a str,
}

/// Read legacy model values at the points where confirmation needs them.
pub trait ReceiverTargetParent {
    type ValidationError;

    fn record(&self) -> ReceiverParentRecord<'_>;
    fn home(&self) -> Option<impl ReceiverTargetHome + '_>;

    /// Existing unpublished recovery validation, only for a record carrying quiescence.
    fn validate_quiescent_recovery(&self) -> Option<Result<(), Self::ValidationError>>;
}

/// Exact Home observations, backed by the existing model validation.
pub trait ReceiverTargetHome {
    type ValidationError;

    fn validate(&self, sandbox: &SandboxId) -> Result<(), Self::ValidationError>;
    fn attachment(&self) -> Option<HomeVolumeAttachment>;
    fn has_native_reservation(&self) -> bool;
    fn retained_native_claim(&self) -> Option<&NativePoolClaim>;
    fn same_template_policy(&self, stored: &NativePoolClaim, attached: &NativePoolClaim) -> bool;
}

// formal: no decision — Borrow the exact identifiers from the persisted provider request.
fn native_claim_request_ids(request: &NativePoolClaimRequest) -> NativeClaimRequestIds<'_> {
    NativeClaimRequestIds {
        pool_name: &request.pool.name,
        pool_uid: &request.pool.uid,
        template_name: &request.pool.template_name,
        template_uid: &request.pool.template_uid,
        configuration: &request.pool.config_sha256,
        volume: &request.home.volume_id,
        sandbox: &request.home.sandbox_id,
        scope: request.home.scope.as_ref().map(HomeVolumeScope::as_str),
    }
}

// formal: no decision — Borrow each field of the recorded Home policy.
fn native_claim_home_policy(policy: &HomeVolumePolicy) -> NativeClaimHomePolicy<'_> {
    NativeClaimHomePolicy {
        mode: match policy.mode {
            HomeVolumeMode::LegacySnapshot => NativeClaimHomeMode::Snapshot,
            HomeVolumeMode::NativeVctEmptyV1 => NativeClaimHomeMode::NativeEmpty,
            HomeVolumeMode::NativeVctFullHomeV2 => NativeClaimHomeMode::NativeFull,
        },
        storage_class: &policy.storage_class,
        capacity_gib: policy.capacity_gib,
        template: &policy.template_name,
        generation: &policy.template_generation,
    }
}

// formal: no decision — Borrow each plain policy field and use the observed ordered lists.
fn native_claim_policies<'a>(
    request: &'a NativePoolClaimRequest,
    image_labels: &'a [(&'a str, &'a str)],
    image_pull_secrets: &'a [&'a str],
) -> NativeClaimPolicies<'a> {
    let spec = &request.pool.spec;
    let pod = &request.pool.pod_policy;
    NativeClaimPolicies {
        cold_canary: spec.cold_canary,
        pool_generation: spec.generation,
        image: &spec.image.uri,
        image_labels,
        cpu_millis: spec.cpu_millis,
        memory_mib: spec.memory_mib,
        pool_home: native_claim_home_policy(&spec.home),
        allocation_home: native_claim_home_policy(&request.home.policy),
        runtime_class: pod.runtime_class.as_deref(),
        service_account: &pod.service_account,
        image_pull_secrets,
        fs_group_on_root_mismatch: pod.fs_group_change_policy.is_some(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiverTarget {
    pub handle: RuntimeHandle,
    pub runtime: RuntimeIdentity,
    pub member: String,
    pub epoch: u64,
}

impl ReceiverTarget {
    // formal: no decision — Borrow the exact target coordinates, including its independent handle.
    pub fn identity(&self) -> ReceiverTargetIdentity<'_> {
        ReceiverTargetIdentity {
            handle: self.handle.as_str(),
            sandbox: &self.runtime.sandbox_id,
            member: &self.member,
            epoch: self.epoch,
            generation: self.runtime.generation,
            boot: &self.runtime.boot_id,
            home: &self.runtime.home_identity,
        }
    }

    // formal: core — Qualify the observed Sandbox status before resolving its recorded runtime and Home. | receiver::active_receiver_parent
    pub fn active(parent: &impl ReceiverTargetParent, member: &str, epoch: u64) -> Option<Self> {
        if !active_receiver_parent(parent.record().status) {
            return None;
        }
        Self::from_binding(parent, member, epoch)
    }

    // formal: core — Resolve the existing allocation and compare the exact present binding generation with the claimed generation. | receiver::anchored_receiver_generation_matches
    pub fn allocated_operation(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
    ) -> Option<Self> {
        let allocation_id =
            DeterministicKeyTree::runtime_allocation_name(parent.record().id.as_str());
        let attachment = Self::allocated_home(ctx, parent, &allocation_id)?;
        let binding = parent.record().runtime?;
        if !anchored_receiver_generation_matches(
            binding.provision_generation?,
            ctx.runtime_generation,
        ) {
            return None;
        }
        Self::allocated_receiver(ctx, binding, attachment)
    }

    /// The cold reader has pinned the original dispatch marker and native
    /// attachment on the exact live Create or Create rollback row.
    // formal: core — Check the exact parent before its Home read, then compare the bound handle, native name and UID. | validated Home receipt | Each later check runs only after a yes, and the first refusal is returned. Also decided by receiver::cold_binding_names_receiver. | receiver::cold_receiver_parent_matches
    pub fn cold_native_create(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
    ) -> Option<Self> {
        let record = parent.record();
        if !cold_receiver_parent_matches(
            record.status,
            record.lease,
            &ctx.lease,
            record.id.as_str(),
            ctx.sandbox_id.as_str(),
        ) {
            return None;
        }
        let binding = record.runtime?;
        let generation = binding.provision_generation?;
        let valid_boot = binding.valid_boot_id();
        if !cold_binding_names_receiver(generation, ctx.runtime_generation, valid_boot) {
            return None;
        }
        let attachment = parent.home()?.attachment()?;
        let origin = attachment.receipt.native_authority.as_ref()?;
        let name = origin.claim.sandbox_name.as_deref()?;
        if !cold_native_handle_matches(
            binding.runtime_id.as_bytes(),
            name.as_bytes(),
            origin.sandbox_uid.as_bytes(),
        ) {
            return None;
        }
        Self::allocated_receiver(ctx, binding, attachment)
    }

    /// B3 pins the verified boot to the persisted Resume permit. The stopped
    /// source cannot supply receiver authority for a replacement generation.
    // formal: core — Construct the replacement from the exact qualifying persisted request. | receiver::matches_revive_replacement
    pub fn revive_replacement(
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

    // formal: core — Compare the persisted target and requested runtime, boot and Home through the exact recovery rule. | receiver::matches_revive_replacement
    pub fn matches_revive_replacement(
        ctx: &OperationContext,
        runtime_id: &str,
        boot_id: &str,
        home_identity: &str,
    ) -> bool {
        matches_revive_replacement(
            ctx.lease.op_kind,
            ctx.lease.phase,
            ctx.runtime_generation,
            &ctx.quiescence_target,
            ReceiverIdentity {
                runtime: runtime_id,
                boot: boot_id,
                home: home_identity,
            },
        )
    }

    // formal: core — Check the exact admitted receipt and parent before resolving the native Home and binding. | receiver::idle_reopen_receipt_matches
    pub fn idle_reopen(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
        receipt: ReceiverReopenReceipt<'_>,
    ) -> Option<Self> {
        let record = parent.record();
        if !idle_reopen_receipt_matches(
            record.status,
            record.lease,
            &ctx.lease,
            receipt.sandbox.as_str(),
            ctx.sandbox_id.as_str(),
            (receipt.owner, record.owner),
            receipt.operation_id,
        ) {
            return None;
        }
        let attachment = Self::allocated_home(ctx, parent, record.id.as_str())?;
        attachment.receipt.native_authority.as_ref()?;
        let target = Self::allocated_receiver(ctx, record.runtime?, attachment)?;
        idle_reopen_binding_matches(
            ReceiverIdentity {
                runtime: &receipt.binding.runtime_id,
                home: receipt.home,
                boot: receipt.boot,
            },
            ReceiverIdentity {
                runtime: target.handle.as_str(),
                home: &target.runtime.home_identity,
                boot: &target.runtime.boot_id,
            },
            target.runtime.generation,
            receipt.binding.provision_generation,
            ctx.runtime_generation,
        )
        .then_some(target)
    }

    // formal: core — Compare the canonical binding before observing its Home and forming the allocated receiver. | receiver::image_update_home_eligible
    pub fn image_update_original(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
        original: &RuntimeBinding,
        target_generation: u64,
    ) -> Option<Self> {
        let observed = parent.record().runtime?;
        if !same_runtime_binding(observed, original) {
            return None;
        }
        let attachment = Self::image_update_home(ctx, parent, original, target_generation)?;
        Self::allocated_receiver(ctx, original, attachment)
    }

    /// Qualify a replacement named by the admitted launch and its dispatch.
    /// For unpublished recovery, the suspended binding cannot grant its old
    /// receiver, but it still identifies the source of the replacement.
    // formal: core — Check the original binding and replacement generation, then compare the exact identity under the validated Home. | validated Home and recovery receipt | The recovery is validated only for the exact suspended binding; otherwise a no is passed forward and the rule decides from every part. Also decided by receiver::replacement_source_matches. | receiver::image_update_replacement_ids_match
    pub fn image_update_replacement(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
        original: &RuntimeBinding,
        target_generation: u64,
        runtime_id: String,
        runtime: RuntimeIdentity,
    ) -> Option<Self> {
        let attachment = Self::image_update_home(ctx, parent, original, target_generation)?;
        let record = parent.record();
        let active = record
            .runtime
            .map(|binding| active_image_update_source_matches(binding, original));
        let suspended = record
            .suspended_runtime
            .is_some_and(|binding| same_runtime_binding(binding, original));
        // The recovery is validated only for the exact suspended binding.
        let recovery = if active.is_none() && suspended {
            parent
                .validate_quiescent_recovery()
                .map(|validation| validation.is_ok())
        } else {
            None
        };
        let source_matches = replacement_source_matches(active, suspended, recovery);
        let generation = image_update_replacement_generation(ctx.lease.phase, target_generation)?;
        if !source_matches {
            return None;
        }
        if !image_update_replacement_ids_match(
            (&original.runtime_id, record.id.as_str()),
            (&runtime_id, &runtime.sandbox_id),
        ) {
            return None;
        }
        let home_identity = attachment.identity().ok()?;
        if !image_update_replacement_receipt_matches(
            (&home_identity, &runtime.home_identity),
            original.boot_id.as_deref(),
            &runtime.boot_id,
            (generation, runtime.generation),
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

    // formal: core — Check operation kind, parent status and generations before native Home validation. | receiver::image_update_home_eligible
    fn image_update_home(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
        original: &RuntimeBinding,
        target_generation: u64,
    ) -> Option<HomeVolumeAttachment> {
        if !image_update_home_eligible(
            ctx.lease.op_kind,
            parent.record().status,
            ctx.runtime_generation,
            target_generation,
            original.provision_generation,
        ) {
            return None;
        }
        let attachment = Self::allocated_home(ctx, parent, parent.record().id.as_str())?;
        attachment.receipt.native_authority.as_ref()?;
        Some(attachment)
    }

    // formal: core — Carry the validated Home identity into the bound receiver. | receiver::receiver_runtime_binding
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

    // formal: core — Qualify the allocation before observing its Home, then compare the exact recorded native claim with the attachment receipt. | receiver::allocated_receiver_home_matches
    fn allocated_home(
        ctx: &OperationContext,
        parent: &impl ReceiverTargetParent,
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
        let record = parent.record();
        if !allocated_receiver_home_matches(
            &ctx.resource,
            record.id.as_str(),
            ctx.sandbox_id.as_str(),
            allocation_id,
            expected_allocation_id,
            controller.is_some(),
        ) {
            return None;
        }
        let home = parent.home()?;
        home.validate(record.id).ok()?;
        let attachment = home.attachment()?;
        match allocated_home_route(
            claim.as_ref(),
            attachment.receipt.native_authority.as_deref(),
            home.has_native_reservation(),
        ) {
            AllocatedHomeRoute::Plain => {}
            AllocatedHomeRoute::Native(expected, authority) => {
                let stored = home.retained_native_claim()?;
                let stored_labels = stored
                    .request
                    .pool
                    .spec
                    .image
                    .labels
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect::<Vec<_>>();
                let receipt_labels = authority
                    .claim
                    .request
                    .pool
                    .spec
                    .image
                    .labels
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect::<Vec<_>>();
                let stored_secrets = stored
                    .request
                    .pool
                    .pod_policy
                    .image_pull_secrets
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                let receipt_secrets = authority
                    .claim
                    .request
                    .pool
                    .pod_policy
                    .image_pull_secrets
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>();
                if !receiver_native_claim_matches(ReceiverNativeClaim {
                    stored: ReceiverClaimIdentity {
                        uid: &stored.uid,
                        name: &stored.name,
                        sandbox_name: stored.sandbox_name.as_deref(),
                    },
                    receipt: ReceiverClaimIdentity {
                        uid: &authority.claim.uid,
                        name: &authority.claim.name,
                        sandbox_name: authority.claim.sandbox_name.as_deref(),
                    },
                    expected_uid: &expected.uid,
                    stored_version: &stored.resource_version,
                    expected_version: &expected.resource_version,
                    stored_request: native_claim_request_ids(&stored.request),
                    receipt_request: native_claim_request_ids(&authority.claim.request),
                    stored_policies: native_claim_policies(
                        &stored.request,
                        &stored_labels,
                        &stored_secrets,
                    ),
                    receipt_policies: native_claim_policies(
                        &authority.claim.request,
                        &receipt_labels,
                        &receipt_secrets,
                    ),
                    network_policy_match: home.same_template_policy(stored, &authority.claim),
                    stored_generation: stored.request.runtime_generation,
                    receipt_generation: authority.claim.request.runtime_generation,
                    expected_generation: ctx.runtime_generation,
                    operation: ctx.lease.op_kind,
                }) {
                    return None;
                }
            }
            AllocatedHomeRoute::Refuse => return None,
        }
        Some(attachment)
    }

    // formal: core — Read the exact binding and Home attachment before building the target. | receiver::receiver_runtime_binding
    fn from_binding(parent: &impl ReceiverTargetParent, member: &str, epoch: u64) -> Option<Self> {
        let record = parent.record();
        let binding = record.runtime?;
        let identity = parent.home()?.attachment()?.identity().ok()?;
        Self::from_runtime_binding(record.id, binding, identity, member, epoch)
    }

    // formal: core — Project the committed binding and construct the adapter identity using the admitted generation and boot. | receiver::receiver_runtime_binding
    fn from_runtime_binding(
        sandbox_id: &SandboxId,
        binding: &RuntimeBinding,
        home_identity: String,
        member: &str,
        epoch: u64,
    ) -> Option<Self> {
        let (generation, boot_id) = receiver_runtime_binding(
            binding.provision_generation,
            binding.boot_id.as_deref(),
            &binding.runtime_id,
        )?;
        Some(Self {
            handle: RuntimeHandle::new(&binding.runtime_id),
            runtime: RuntimeIdentity {
                sandbox_id: sandbox_id.to_string(),
                generation,
                boot_id: boot_id.to_owned(),
                home_identity,
            },
            member: member.into(),
            epoch,
        })
    }

    // formal: no decision — Copy the admitted receiver identity into its wire owner.
    pub fn owner(&self) -> SandboxTransportOwner {
        SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: self.runtime.clone(),
            instance_id: self.member.clone(),
            epoch: self.epoch,
        }
    }

    // formal: no decision — Borrow the exact admitted wire-owner coordinates.
    pub fn borrowed_owner(&self) -> SandboxOwnerToken<'_> {
        SandboxOwnerToken {
            protocol: OWNER_PROTOCOL_VERSION,
            member: &self.member,
            epoch: self.epoch,
            sandbox: &self.runtime.sandbox_id,
            generation: self.runtime.generation,
            boot: &self.runtime.boot_id,
            home: &self.runtime.home_identity,
        }
    }

    // formal: core — Project the exact claimed resource and target, then build the adapter target from the retained evidence. | receiver::retained_sandbox_receiver
    pub fn retained_operation(ctx: &OperationContext) -> Option<Self> {
        let claim = ctx.receiver_claim();
        let retained = retained_sandbox_receiver(claim.resource, claim.target)?;
        Some(Self {
            handle: RuntimeHandle(retained.runtime.to_owned()),
            runtime: RuntimeIdentity {
                sandbox_id: ctx.sandbox_id.to_string(),
                generation: ctx.runtime_generation,
                boot_id: retained.boot.to_owned(),
                home_identity: retained.home.to_owned(),
            },
            member: ctx.lease.owner_member.clone(),
            epoch: ctx.owner_epoch,
        })
    }
}
