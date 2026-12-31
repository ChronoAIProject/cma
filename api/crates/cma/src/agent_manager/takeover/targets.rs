use crate::sandbox::worker::fenced_timeout::{
    OperationContext, QuiescenceTarget,
};
use cma_operation_runner::receiver::{
    active_image_update_source_matches, active_receiver_parent, allocated_home_route,
    allocated_receiver_home_matches, AllocatedHomeRoute,
    anchored_receiver_generation_matches,
    cold_native_handle_matches, cold_receiver_parent_matches, idle_reopen_binding_matches,
    idle_reopen_receipt_matches, image_update_home_eligible, image_update_replacement_generation,
    image_update_replacement_ids_match, image_update_replacement_receipt_matches,
    matches_revive_replacement, receiver_native_claim_matches, receiver_runtime_binding,
    retained_sandbox_receiver, same_runtime_binding, NativeClaimHomeMode, NativeClaimHomePolicy, NativeClaimPolicies,
    NativeClaimRequestIds, ReceiverClaimIdentity, ReceiverIdentity, ReceiverNativeClaim, ReviveFrom,
};
use layer2_core::{
    sandbox::{
        lifecycle::MajorOpKind, RetainedReopenReceipt, RuntimeBinding, Sandbox,
    },
    DeterministicKeyTree,
};
use layer3_adapter::{
    owner_protocol::{SandboxTransportOwner, OWNER_PROTOCOL_VERSION},
    wire::v4::RuntimeIdentity,
    HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, RuntimeHandle,
};

// formal: no decision — Borrow the exact identifiers from the persisted provider request.
fn native_claim_request_ids(
    request: &layer3_adapter::agent_sandbox::NativePoolClaimRequest,
) -> NativeClaimRequestIds<'_> {
    NativeClaimRequestIds {
        pool_name: &request.pool.name,
        pool_uid: &request.pool.uid,
        template_name: &request.pool.template_name,
        template_uid: &request.pool.template_uid,
        configuration: &request.pool.config_sha256,
        volume: &request.home.volume_id,
        sandbox: &request.home.sandbox_id,
        scope: request
            .home
            .scope
            .as_ref()
            .map(layer3_adapter::HomeVolumeScope::as_str),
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
    request: &'a layer3_adapter::agent_sandbox::NativePoolClaimRequest,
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
pub(crate) struct ReceiverTarget {
    pub(crate) handle: RuntimeHandle,
    pub(crate) runtime: RuntimeIdentity,
    pub(crate) member: String,
    pub(crate) epoch: u64,
}

impl ReceiverTarget {
    // formal: core — Qualify the observed Sandbox status before resolving its recorded runtime and Home. | receiver::active_receiver_parent
    pub(super) fn active(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        if !active_receiver_parent(sandbox.status) {
            return None;
        }
        Self::from_binding(sandbox, member, epoch)
    }

    // formal: core — Resolve the existing allocation and compare the exact present binding generation with the claimed generation. | receiver::anchored_receiver_generation_matches
    pub(super) fn allocated_operation(ctx: &OperationContext, sandbox: &Sandbox) -> Option<Self> {
        let allocation_id = DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str());
        let attachment = Self::allocated_home(ctx, sandbox, &allocation_id)?;
        let binding = sandbox.runtime.as_ref()?;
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
    // formal: blocked — Decode the Home attachment after receiver::cold_receiver_parent_matches and apply receiver::cold_native_handle_matches to the exact handle, name and UID. The proved Sandbox Domain boot validator is on the owner intake. | cold_native_receiver_uses_the_bound_boot_without_rewriting_the_allocation
    pub(super) fn cold_native_create(ctx: &OperationContext, sandbox: &Sandbox) -> Option<Self> {
        if !cold_receiver_parent_matches(
            sandbox.status,
            sandbox.operation_lease(),
            &ctx.lease,
            sandbox.id.as_str(),
            ctx.sandbox_id.as_str(),
        ) {
            return None;
        }
        let binding = sandbox.runtime.as_ref()?;
        if !anchored_receiver_generation_matches(
            binding.provision_generation?,
            ctx.runtime_generation,
        ) || !binding.valid_boot_id()
        {
            return None;
        }
        let attachment = sandbox.lifecycle.home.as_ref()?.attachment()?;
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

    // formal: blocked — Project the legacy operation context and quiescence target; the runner proves the recovery identity rule. | revive_replacement_refuses_missing_identity_and_agent_slot_authority
    pub(super) fn matches_revive_replacement(
        ctx: &OperationContext,
        runtime_id: &str,
        boot_id: &str,
        home_identity: &str,
    ) -> bool {
        let source = match &ctx.quiescence_target {
            QuiescenceTarget::Allocation { .. } => ReviveFrom::Allocation,
            QuiescenceTarget::RetainedRuntime {
                runtime_id: source,
                boot_id: old_boot,
                home_identity: home,
            } => ReviveFrom::RetainedRuntime {
                runtime: source,
                boot: old_boot,
                home,
            },
            QuiescenceTarget::AgentSlot { .. } => ReviveFrom::AgentSlot,
        };
        matches_revive_replacement(
            ctx.lease.op_kind,
            ctx.lease.phase,
            ctx.runtime_generation,
            source,
            ReceiverIdentity {
                runtime: runtime_id,
                boot: boot_id,
                home: home_identity,
            },
        )
    }

    // formal: blocked — Resolve the native Home attachment and compare legacy owner identity around the proved receipt and runtime checks. | idle_reopen_matches_the_admitted_boot_and_current_home
    pub(super) fn idle_reopen(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        receipt: &RetainedReopenReceipt,
    ) -> Option<Self> {
        if !idle_reopen_receipt_matches(
            sandbox.status,
            sandbox.operation_lease(),
            &ctx.lease,
            receipt.sandbox_id.as_str(),
            ctx.sandbox_id.as_str(),
            (receipt.owner.as_str(), sandbox.owner.as_str()),
            &receipt.accepted.operation_id,
        ) {
            return None;
        }
        let attachment = Self::allocated_home(ctx, sandbox, sandbox.id.as_str())?;
        attachment.receipt.native_authority.as_ref()?;
        let target = Self::allocated_receiver(ctx, sandbox.runtime.as_ref()?, attachment)?;
        let admitted = &receipt.proof;
        idle_reopen_binding_matches(
            ReceiverIdentity {
                runtime: &admitted.expected_runtime.runtime_id,
                home: &admitted.home_identity,
                boot: &admitted.observed_boot,
            },
            ReceiverIdentity {
                runtime: target.handle.as_str(),
                home: &target.runtime.home_identity,
                boot: &target.runtime.boot_id,
            },
            target.runtime.generation,
            admitted.expected_runtime.provision_generation,
            ctx.runtime_generation,
        )
        .then_some(target)
    }

    // formal: core — Compare the canonical binding before observing its Home and forming the allocated receiver. | cma_sandbox_domain::runtime_binding::same_runtime_binding
    pub(super) fn image_update_original(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeBinding,
        target_generation: u64,
    ) -> Option<Self> {
        let observed = sandbox.runtime.as_ref()?;
        if !same_runtime_binding(observed, original) {
            return None;
        }
        let attachment = Self::image_update_home(ctx, sandbox, original, target_generation)?;
        Self::allocated_receiver(ctx, original, attachment)
    }

    /// Qualify a replacement named by the admitted launch and its dispatch.
    /// For unpublished recovery, the suspended binding cannot grant its old
    /// receiver, but it still identifies the source of the replacement.
    // formal: blocked — Read current or suspended binding evidence, select the generation, and apply receiver::image_update_replacement_ids_match before the legacy Home read and receiver::image_update_replacement_receipt_matches after it. | image_update_replacement_requires_the_matching_leg_and_a_fresh_boot
    pub(super) fn image_update_replacement(
        ctx: &OperationContext,
        sandbox: &Sandbox,
        original: &RuntimeBinding,
        target_generation: u64,
        runtime_id: String,
        runtime: RuntimeIdentity,
    ) -> Option<Self> {
        let attachment = Self::image_update_home(ctx, sandbox, original, target_generation)?;
        let source_matches = match &sandbox.runtime {
            Some(binding) => active_image_update_source_matches(binding, original),
            None => match sandbox.lifecycle.suspended_runtime.as_deref() {
                Some(binding) if same_runtime_binding(binding, original) => sandbox
                    .lifecycle
                    .unpublished_recovery
                    .as_ref()
                    .is_some_and(|recovery| {
                        recovery.quiescence.is_some() && recovery.validate_for(sandbox).is_ok()
                    }),
                _ => false,
            },
        };
        let generation = image_update_replacement_generation(ctx.lease.phase, target_generation)?;
        if !source_matches {
            return None;
        }
        if !image_update_replacement_ids_match(
            (&original.runtime_id, sandbox.id.as_str()),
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

    // formal: blocked — The runner checks operation kind, Sandbox status and generations before native home validation. | image_update_original_requires_an_older_nonzero_binding_generation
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

    // formal: blocked — Decode and validate the retained native claim and receipt after the runner checks the allocation identity. | allocated_receiver_requires_the_canonical_allocation_and_no_controller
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
        if !allocated_receiver_home_matches(
            &ctx.resource,
            sandbox.id.as_str(),
            ctx.sandbox_id.as_str(),
            allocation_id,
            expected_allocation_id,
            controller.is_some(),
        ) {
            return None;
        }
        let home = sandbox.lifecycle.home.as_ref()?;
        home.validate(&sandbox.id).ok()?;
        let attachment = home.attachment()?;
        match allocated_home_route(
            claim.as_ref(),
            attachment.receipt.native_authority.as_deref(),
            home.native_pool.is_some(),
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
                    network_policy_match: stored.request.pool.pod_policy.template_network_policy
                        == authority
                            .claim
                            .request
                            .pool
                            .pod_policy
                            .template_network_policy,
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

    // formal: core — Project the committed binding and construct the adapter identity using the admitted generation and boot. | receiver::receiver_runtime_binding
    fn from_runtime_binding(
        sandbox_id: &layer2_core::SandboxId,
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

    pub(super) fn owner(&self) -> SandboxTransportOwner {
        SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: self.runtime.clone(),
            instance_id: self.member.clone(),
            epoch: self.epoch,
        }
    }

    // formal: core — Project the exact claimed resource and target, then build the adapter target from the retained evidence. | receiver::retained_sandbox_receiver
    pub(super) fn retained_operation(ctx: &OperationContext) -> Option<Self> {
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
