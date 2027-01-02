use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceTarget,
};
use cma_operation_runner::fenced_timeout::image_provider_rules::{
    image_takeover_original, image_takeover_receiver, image_takeover_recovery,
    image_takeover_source, ImageTakeoverDispatch, ImageTakeoverHome, ImageTakeoverReceiver,
    ImageTakeoverSource,
};
use cma_operation_runner::fenced_timeout::image_update_rules::image_home_identity;
use cma_operation_runner::fenced_timeout::receiver_authority_rules::SandboxOwnerToken;
use cma_operation_runner::receiver::{
    allocated_receiver_home_matches, cold_receiver_parent_matches, idle_reopen_binding_matches,
    idle_reopen_receipt_matches, image_update_home_eligible, image_update_replacement_generation,
    matches_revive_replacement, receiver_native_claim_matches, receiver_runtime_binding,
    NativeClaimHomeMode, NativeClaimHomePolicy, NativeClaimPolicies, NativeClaimRequestIds,
    ReceiverClaimIdentity, ReceiverIdentity, ReceiverNativeClaim, ReviveFrom,
};
use cma_operation_runner::receiver_claim_rules::{
    cold_native_binding, created_generation, home_evidence, receiver_parent, retained_receiver,
    HomeEvidence, ReceiverParent,
};
use cma_sandbox_ops::runtime_mapping::same_network_policy;
use layer2_core::{
    sandbox::{lifecycle::MajorOpKind, RetainedReopenReceipt, RuntimeBinding, Sandbox},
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
    // formal: core — Build the receiver of an Active Sandbox from its committed binding. | Adapter identity | An absent binding or Home passes through. | cma_operation_runner::receiver_claim_rules::receiver_parent
    pub(super) fn active(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        if !matches!(receiver_parent(sandbox.status), ReceiverParent::Active) {
            return None;
        }
        Self::from_binding(sandbox, member, epoch)
    }

    // formal: core — Build the receiver of a created allocation from its Home and its binding. | Adapter identity | An absent Home or binding passes through. | cma_operation_runner::receiver_claim_rules::created_generation
    pub(super) fn allocated_operation(ctx: &OperationContext, sandbox: &Sandbox) -> Option<Self> {
        let allocation_id = DeterministicKeyTree::runtime_allocation_name(sandbox.id.as_str());
        let attachment = Self::allocated_home(ctx, sandbox, &allocation_id)?;
        let binding = sandbox.runtime.as_ref()?;
        if !created_generation(binding.provision_generation, ctx.runtime_generation) {
            return None;
        }
        Self::allocated_receiver(ctx, binding, attachment)
    }

    /// The cold reader has pinned the original dispatch marker and native
    /// attachment on the exact live Create or Create rollback row.
    // formal: core — Build the receiver of a cold Create from its bound native attachment. | Adapter identity and text of the native handle | Every refusal is the same. Also decided by cma_operation_runner::receiver::cold_receiver_parent_matches. | cma_operation_runner::receiver_claim_rules::cold_native_binding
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
        let attachment = sandbox.lifecycle.home.as_ref()?.attachment()?;
        let origin = attachment.receipt.native_authority.as_ref()?;
        let name = origin.claim.sandbox_name.as_deref()?;
        let bound_handle = format!("agent-sandbox:{name}:{}", origin.sandbox_uid);
        if !cold_native_binding(
            binding.provision_generation,
            ctx.runtime_generation,
            binding.valid_boot_id(),
            &binding.runtime_id,
            &bound_handle,
        ) {
            return None;
        }
        Self::allocated_receiver(ctx, binding, attachment)
    }

    /// B3 pins the verified boot to the persisted Resume permit. The stopped
    /// source cannot supply receiver authority for a replacement generation.
    // formal: core — Build the replacement receiver of a Revive. | Adapter identity | The facts come from the operation and the recorded target. | cma_operation_runner::receiver::matches_revive_replacement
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

    // formal: core — Project the operation and its recorded source. | Operation context | One to one, without a default. | cma_operation_runner::receiver::matches_revive_replacement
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

    // formal: core — Build the receiver of an idle Reopen from its receipt and Home. | Home record and adapter identity | A missing Home or runtime passes through. Also decided by cma_operation_runner::receiver::idle_reopen_receipt_matches. | cma_operation_runner::receiver::idle_reopen_binding_matches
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

    // formal: core — Use the exact live admission before resolving the native Home and receiver. | Home record and adapter identity | The Runner checks the actual retained binding before the Home and receiver reads. Also decided by cma_operation_runner::receiver::image_update_home_eligible. | cma_operation_runner::fenced_timeout::image_provider_rules::image_takeover_original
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
    // formal: core — Qualify the admitted dispatch against the original source and exact native Home. | Home record and adapter identity | Read unpublished recovery only for the exact suspended binding. Also decided by cma_operation_runner::fenced_timeout::image_update_rules::image_home_identity, cma_operation_runner::fenced_timeout::image_provider_rules::image_takeover_source, cma_operation_runner::fenced_timeout::image_provider_rules::image_takeover_recovery and cma_operation_runner::receiver::image_update_replacement_generation. | cma_operation_runner::fenced_timeout::image_provider_rules::image_takeover_receiver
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
        let home = image_home_identity(attachment.identity());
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

    // formal: core — Resolve the original native Home under the admitted operation. | Home record | A missing native authority passes through. | cma_operation_runner::receiver::image_update_home_eligible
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

    // formal: no decision — Name the owner of the operation for the binding. | Adapter identity | A Home without an identity passes through. Decided by cma_operation_runner::fenced_timeout::image_update_rules::image_home_identity and cma_operation_runner::receiver::receiver_runtime_binding.
    fn allocated_receiver(
        ctx: &OperationContext,
        binding: &RuntimeBinding,
        attachment: HomeVolumeAttachment,
    ) -> Option<Self> {
        Self::from_runtime_binding(
            &ctx.sandbox_id,
            binding,
            image_home_identity(attachment.identity())?,
            &ctx.lease.owner_member,
            ctx.owner_epoch,
        )
    }

    // formal: blocked — Validate the original Home and compare the admitted native authority. | Home validation and attachment | Apply image_home_identity to the Home read, then use allocated_receiver_home_matches, home_evidence and receiver_native_claim_matches on the actual claim. | agent_manager::takeover::tests::image_receiver_checks_the_admitted_claim_and_the_full_native_receipt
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
            ctx.resource == OperationResource::Sandbox,
            sandbox.id.as_str(),
            ctx.sandbox_id.as_str(),
            allocation_id,
            expected_allocation_id,
            controller.is_some(),
        ) {
            return None;
        }
        let home = sandbox.lifecycle.home.as_ref()?;
        image_home_identity(home.validate(&sandbox.id))?;
        let attachment = home.attachment()?;
        let authority = attachment.receipt.native_authority.as_deref();
        let evidence = home_evidence(
            claim.is_some(),
            authority.is_some(),
            home.native_pool.is_some(),
        );
        match (evidence, claim, authority) {
            (HomeEvidence::Unclaimed, ..) => {}
            (HomeEvidence::CompareClaim, Some(expected), Some(authority)) => {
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
                    network_policy_match: same_network_policy(
                        stored
                            .request
                            .pool
                            .pod_policy
                            .template_network_policy
                            .as_ref(),
                        authority
                            .claim
                            .request
                            .pool
                            .pod_policy
                            .template_network_policy
                            .as_ref(),
                    ),
                    stored_generation: stored.request.runtime_generation,
                    receipt_generation: authority.claim.request.runtime_generation,
                    expected_generation: ctx.runtime_generation,
                    operation: ctx.lease.op_kind,
                }) {
                    return None;
                }
            }
            _ => return None,
        }
        Some(attachment)
    }

    // formal: no decision — Read the Home identity of the committed binding. | Home record and adapter identity | A missing part passes through. Decided by cma_operation_runner::fenced_timeout::image_update_rules::image_home_identity and cma_operation_runner::receiver::receiver_runtime_binding.
    fn from_binding(sandbox: &Sandbox, member: &str, epoch: u64) -> Option<Self> {
        let binding = sandbox.runtime.as_ref()?;
        let attachment = sandbox.lifecycle.home.as_ref()?.attachment()?;
        let identity = image_home_identity(attachment.identity())?;
        Self::from_runtime_binding(&sandbox.id, binding, identity, member, epoch)
    }

    // formal: core — Build the receiver from the committed binding. | Adapter identity | A refused binding passes through. | cma_operation_runner::receiver::receiver_runtime_binding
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

    // formal: no decision — Borrow the owner fields of this receiver. | Adapter identity | Used only for the comparison of cma_operation_runner::receiver_custody_rules::same_owner.
    pub(super) fn token(&self) -> SandboxOwnerToken<'_> {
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

    // formal: no decision — Borrow the owner fields and the handle. | Adapter identity | Used only for the comparison of cma_operation_runner::receiver_custody_rules::same_receiver.
    pub(super) fn named(&self) -> (SandboxOwnerToken<'_>, &str) {
        (self.token(), self.handle.as_str())
    }

    // formal: no decision — Copy the owner fields of this receiver into the wire token. | Adapter identity | No field is compared or left out.
    pub(super) fn owner(&self) -> SandboxTransportOwner {
        SandboxTransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            runtime: self.runtime.clone(),
            instance_id: self.member.clone(),
            epoch: self.epoch,
        }
    }

    // formal: core — Build the receiver of a retained runtime from the recorded target. | Adapter identity | Another target has no recorded runtime. | cma_operation_runner::receiver_claim_rules::retained_receiver
    pub(super) fn retained_operation(ctx: &OperationContext) -> Option<Self> {
        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &ctx.quiescence_target
        else {
            return None;
        };
        retained_receiver(ctx.resource == OperationResource::Sandbox, runtime_id).then(|| Self {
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
