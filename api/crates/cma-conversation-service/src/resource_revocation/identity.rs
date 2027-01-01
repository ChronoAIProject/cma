use crate::revocation_rules::RetainedIdentity;
use layer2_core::resource_access::execution::{
    BarrierReceiptV1, ExecutionError, ExecutionResult, MemberKey, RevocationOperationV1,
};
use layer2_core::resource_access::{
    ResourceActor, ResourceOwner, ResourceSelector, ShareChange, ShareMode,
};

// formal: blocked — Preserve the complete frozen revocation identity. | Layer 2 RevocationOperationV1 | Project the original validated operation and refuse an unsupported change. | resource_revocation::identity::tests::raw_frozen_operation_keeps_the_identity_and_change_scope
pub(super) fn frozen_identity(
    operation: &RevocationOperationV1,
) -> ExecutionResult<RetainedIdentity<'_, 18, 12>> {
    let intent = &operation.intent;
    let (selector_kind, selector) = match &intent.selector {
        ResourceSelector::Agent { agent_id } => (0, agent_id.as_str()),
        ResourceSelector::Sandbox { sandbox_id } => (1, sandbox_id.as_str()),
    };
    let (owner_kind, owner) = match &intent.owner {
        ResourceOwner::Person { subject } => (0, subject.as_str()),
        ResourceOwner::Organization { subject } => (1, subject.as_str()),
    };
    let (actor_kind, actor) = actor_identity(&intent.actor);
    let (change, share) = match &intent.change {
        ShareChange::Revoke { share_id } => (0, share_id.as_str()),
        ShareChange::SetMode { share_id, mode } => {
            let kind = match mode {
                ShareMode::View => 1,
                ShareMode::ViewWrite => 2,
                ShareMode::OrgRoles => 3,
            };
            (kind, share_id.as_str())
        }
        _ => return Err(ExecutionError::EvidenceMismatch),
    };

    Ok(RetainedIdentity {
        text: [
            operation.key.operation_id.as_str(),
            operation.key.family.origin.as_str(),
            operation.key.family.share_id.as_str(),
            selector,
            owner,
            actor[0],
            actor[1],
            actor[2],
            actor[3],
            actor[4],
            intent.key_sha256.as_str(),
            share,
            intent.sandbox_id.as_str(),
            &intent.sandbox_created_at,
            intent.ancestry.as_str(),
            intent.proposed_id.as_str(),
            &intent.requested_at,
            intent.fingerprint.as_str(),
        ],
        numbers: [
            operation.key.family.generation.get(),
            operation.key.watermark.get(),
            operation.epoch.get(),
            selector_kind,
            owner_kind,
            actor_kind,
            change,
            intent.expected_share_revision,
            intent.original_policy_revision,
            u64::from(operation.frozen_members),
            operation.frozen_at_unix_ms,
            operation.deadline_unix_ms,
        ],
    })
}

// formal: blocked — Preserve exact attribution and its variant. | ResourceActor | Map the original actor and delegation before comparing identities. | resource_revocation::identity::tests::raw_actor_attribution_keeps_every_variant_and_field
fn actor_identity(actor: &ResourceActor) -> (u64, [&str; 5]) {
    match actor {
        ResourceActor::Human { subject } => (0, [subject.as_str(), "", "", "", ""]),
        ResourceActor::Api {
            subject,
            delegation_id: None,
        } => (1, [subject.as_str(), "", "", "", ""]),
        ResourceActor::Api {
            subject,
            delegation_id: Some(delegation),
        } => (2, [subject.as_str(), delegation, "", "", ""]),
        ResourceActor::Trigger { subject, launch_id } => {
            (3, [subject.as_str(), launch_id.as_str(), "", "", ""])
        }
        ResourceActor::Channel {
            bridge_id,
            grant_id,
            platform,
            chat_id,
            sender_id,
        } => (4, [bridge_id, grant_id, platform, chat_id, sender_id]),
    }
}

// formal: blocked — Keep the retained receipt, member variant and exact receiver binding. | Wire BarrierReceiptV1 | Project the original Wire member and stop evidence before the checked comparison. | resource_revocation::identity::tests::raw_barrier_keeps_execution_release_and_receiver_binding
pub(super) fn barrier_identity(receipt: &BarrierReceiptV1) -> RetainedIdentity<'_, 12, 11> {
    let request = &receipt.request;
    let key = &request.revocation;
    let receiver = request.member.receiver();
    let (member_kind, member, dispatch, attempt) = match &request.member {
        MemberKey::Execution { execution } => (
            0,
            [
                execution.command_id.as_str(),
                execution.command_fingerprint.as_str(),
                execution.prompt_id.as_str(),
                execution.turn_id.as_str(),
                execution.agent_id.as_str(),
            ],
            execution.dispatch_sequence.get(),
            execution.attempt.get(),
        ),
        MemberKey::Release { release } => (
            1,
            [
                release.response_id.as_str(),
                release.content_fingerprint.as_str(),
                "",
                "",
                "",
            ],
            0,
            0,
        ),
    };

    RetainedIdentity {
        text: [
            key.operation_id.as_str(),
            key.family.origin.as_str(),
            key.family.share_id.as_str(),
            request.registration.as_str(),
            member[0],
            member[1],
            member[2],
            member[3],
            member[4],
            receiver.instance.as_str(),
            receiver.incarnation.as_str(),
            receiver.boot.as_str(),
        ],
        numbers: [
            u64::from(receipt.protocol),
            receipt.barrier_sequence.get(),
            receipt.durable_watermark.get(),
            u64::from(request.protocol),
            key.family.generation.get(),
            key.watermark.get(),
            request.reason as u64,
            member_kind,
            receiver.kind as u64,
            dispatch,
            attempt,
        ],
    }
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
