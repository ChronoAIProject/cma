use super::{
    decisions, rules, ChannelAuthorityV1, ChannelOwnerKindV1, Generation, ProtocolResult,
    SenderBasisV1, SenderClosingV1, SenderStopReceiptV1, SenderStopRequestV1,
};
use crate::{GrantFamilyKey, ProtectedCapability};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_spec.rs");

// Rule — The entire channel authority must agree, including owner kind and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures channel_authority_rule(left, right, r)))]
pub fn same_channel_authority(left: &ChannelAuthorityV1, right: &ChannelAuthorityV1) -> bool {
    left.issuer.as_str() == right.issuer.as_str()
        && left.record_incarnation.as_str() == right.record_incarnation.as_str()
        && matches!(
            (left.owner_kind, right.owner_kind),
            (ChannelOwnerKindV1::Person, ChannelOwnerKindV1::Person)
                | (
                    ChannelOwnerKindV1::Organization,
                    ChannelOwnerKindV1::Organization
                )
        )
        && left.owner_subject.as_str() == right.owner_subject.as_str()
        && left.generation.get() == right.generation.get()
}

// Rule — Each field identifies the same grant family.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures grant_family_rule(left, right, r)))]
pub fn same_grant_family(left: &GrantFamilyKey, right: &GrantFamilyKey) -> bool {
    left.origin.as_str() == right.origin.as_str()
        && left.share_id.as_str() == right.share_id.as_str()
        && left.generation.get() == right.generation.get()
}

// Rule — Request replays require the complete basis, including any grant and its whole scope.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures sender_basis_rule(left, right, r)))]
pub fn same_sender_basis(left: &SenderBasisV1, right: &SenderBasisV1) -> bool {
    use ProtectedCapability::*;
    match (left, right) {
        (SenderBasisV1::Owner {}, SenderBasisV1::Owner {}) => true,
        (SenderBasisV1::Share { grant: left }, SenderBasisV1::Share { grant: right }) => {
            same_grant_family(&left.family, &right.family)
                && left.share_revision.get() == right.share_revision.get()
                && left.target_ancestry.as_str() == right.target_ancestry.as_str()
                && matches!(
                    (left.capability, right.capability),
                    (ReadDetails, ReadDetails)
                        | (ReadHistory, ReadHistory)
                        | (ReadArtifacts, ReadArtifacts)
                        | (ReadFiles, ReadFiles)
                        | (Prompt, Prompt)
                        | (ResolveApproval, ResolveApproval)
                        | (OperateAgent, OperateAgent)
                )
                && left.policy_revision.get() == right.policy_revision.get()
                && left.actor.as_str() == right.actor.as_str()
        }
        _ => false,
    }
}

// Rule — Request replays require the same closing variant and every field in it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures sender_closing_rule(left, right, r)))]
pub fn same_sender_closing(left: &SenderClosingV1, right: &SenderClosingV1) -> bool {
    use SenderClosingV1::{Channel, Share};
    match (left, right) {
        (
            Channel {
                operation_id,
                authority,
                watermark,
            },
            Channel {
                operation_id: other,
                authority: authority_other,
                watermark: watermark_other,
            },
        ) => {
            operation_id.as_str() == other.as_str()
                && same_channel_authority(authority, authority_other)
                && watermark.get() == watermark_other.get()
        }
        (Share { revocation: left }, Share { revocation: right }) => {
            left.operation_id.as_str() == right.operation_id.as_str()
                && same_grant_family(&left.family, &right.family)
                && left.watermark.get() == right.watermark.get()
        }
        _ => false,
    }
}

// Rule — Exact request evidence includes every identity, closing and scope field.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures sender_request_rule(left, right, r)))]
pub fn same_request(left: &SenderStopRequestV1, right: &SenderStopRequestV1) -> bool {
    left.protocol == right.protocol
        && left.registration.as_str() == right.registration.as_str()
        && decisions::same_sender(&left.sender, &right.sender)
        && same_sender_closing(&left.closing, &right.closing)
        && same_channel_authority(&left.channel, &right.channel)
        && same_sender_basis(&left.basis, &right.basis)
        && left.source_consumer.as_str() == right.source_consumer.as_str()
        && left.custody.as_str() == right.custody.as_str()
        && left.origin.as_str() == right.origin.as_str()
        && left.credential_config.as_str() == right.credential_config.as_str()
        && left.target.as_str() == right.target.as_str()
        && left.effect_id.as_str() == right.effect_id.as_str()
        && left.request_digest.as_str() == right.request_digest.as_str()
}

// Rule — Check the request version, grant revision and exact closing binding in order.
#[expect(
    clippy::redundant_closure,
    reason = "Verus attaches the grant-family contract to the closure"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures request_closing_rule(request, r)))]
pub fn closing_watermark(request: &SenderStopRequestV1) -> ProtocolResult<Generation> {
    let grant = match &request.basis {
        SenderBasisV1::Owner {} => None,
        SenderBasisV1::Share { grant } => Some(decisions::ClosingGrant {
            family: &grant.family,
            share_revision: grant.share_revision.get(),
            policy_revision: grant.policy_revision.get(),
        }),
    };
    let binding = match &request.closing {
        SenderClosingV1::Channel {
            authority,
            watermark,
            ..
        } => rules::ClosingBinding::Channel {
            authority,
            watermark: *watermark,
        },
        SenderClosingV1::Share { revocation } => rules::ClosingBinding::Share {
            family: &revocation.family,
            watermark: revocation.watermark,
        },
    };
    decisions::check_request_closing(
        request.protocol,
        grant,
        binding,
        #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures channel_authority_rule(authority, &request.channel, r)))]
        |authority| same_channel_authority(authority, &request.channel),
        #[cfg_attr(verus_keep_ghost, verus_spec(r: bool => ensures grant_family_rule(revoked, granted, r)))]
        |revoked, granted| same_grant_family(revoked, granted),
    )
}

// Rule — Borrow the complete request and journal and preserve each receipt fence input.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures receipt_projection_rule(receipt, r)))]
pub fn evidence(
    receipt: &SenderStopReceiptV1,
) -> decisions::ReceiptEvidence<'_, SenderStopRequestV1> {
    let SenderStopReceiptV1 {
        protocol,
        request,
        durable_watermark,
        barrier_sequence,
        stop_sequence,
        submitters_closed,
        effects,
    } = receipt;
    decisions::ReceiptEvidence {
        protocol: *protocol,
        request,
        durable_watermark: *durable_watermark,
        barrier_sequence: *barrier_sequence,
        stop_sequence: *stop_sequence,
        submitters_closed: *submitters_closed,
        effects,
    }
}
