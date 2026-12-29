use super::{digest_text, number, opaque_id_text, GrantFamilyKey, ProtocolError};
use decisions::{sender_identities_match, stop_receipt_after_request, ReceiptEvidence};

verus! {
pub open spec fn channel_authority_rule(left: &ChannelAuthorityV1, right: &ChannelAuthorityV1, equal: bool) -> bool {
    equal == (
        (left.owner_kind, number(left.generation), digest_text(&left.owner_subject))
        == (right.owner_kind, number(right.generation), digest_text(&right.owner_subject))
        && (digest_text(&left.issuer), digest_text(&left.record_incarnation))
        == (digest_text(&right.issuer), digest_text(&right.record_incarnation))
    )
}

pub open spec fn grant_family_rule(left: &GrantFamilyKey, right: &GrantFamilyKey, equal: bool) -> bool {
    equal == ((digest_text(&left.origin), opaque_id_text(&left.share_id), number(left.generation))
        == (digest_text(&right.origin), opaque_id_text(&right.share_id), number(right.generation)))
}

pub open spec fn sender_basis_rule(left: &SenderBasisV1, right: &SenderBasisV1, equal: bool) -> bool {
    equal == match (left, right) {
        (SenderBasisV1::Owner {}, SenderBasisV1::Owner {}) => true,
        (SenderBasisV1::Share { grant: l }, SenderBasisV1::Share { grant: r }) => {
            &&& grant_family_rule(&l.family, &r.family, true)
            &&& (number(l.share_revision), number(l.policy_revision), l.capability)
                == (number(r.share_revision), number(r.policy_revision), r.capability)
            &&& (digest_text(&l.target_ancestry), digest_text(&l.actor))
                == (digest_text(&r.target_ancestry), digest_text(&r.actor))
        },
        _ => false,
    }
}

pub open spec fn sender_closing_rule(left: &SenderClosingV1, right: &SenderClosingV1, equal: bool) -> bool {
    equal == match (left, right) {
        (SenderClosingV1::Channel { operation_id: id, authority, watermark },
         SenderClosingV1::Channel { operation_id: other_id, authority: other, watermark: other_watermark }) =>
            channel_authority_rule(authority, other, true)
                && (digest_text(id), number(*watermark)) == (digest_text(other_id), number(*other_watermark)),
        (SenderClosingV1::Share { revocation: l }, SenderClosingV1::Share { revocation: r }) =>
            grant_family_rule(&l.family, &r.family, true)
                && (digest_text(&l.operation_id), number(l.watermark))
                    == (digest_text(&r.operation_id), number(r.watermark)),
        _ => false,
    }
}

pub open spec fn sender_request_rule(left: &SenderStopRequestV1, right: &SenderStopRequestV1, equal: bool) -> bool {
    equal == (
        left.protocol == right.protocol
        && sender_identities_match(&left.sender, &right.sender, true)
        && sender_closing_rule(&left.closing, &right.closing, true)
        && channel_authority_rule(&left.channel, &right.channel, true)
        && sender_basis_rule(&left.basis, &right.basis, true)
        && (digest_text(&left.registration), digest_text(&left.source_consumer), digest_text(&left.custody),
            digest_text(&left.origin), digest_text(&left.credential_config), digest_text(&left.target),
            opaque_id_text(&left.effect_id), digest_text(&left.request_digest))
        == (digest_text(&right.registration), digest_text(&right.source_consumer), digest_text(&right.custody),
            digest_text(&right.origin), digest_text(&right.credential_config), digest_text(&right.target),
            opaque_id_text(&right.effect_id), digest_text(&right.request_digest))
    )
}

pub open spec fn expected_closing(request: &SenderStopRequestV1) -> ProtocolResult<Generation> {
    let valid_revision = match request.basis {
        SenderBasisV1::Owner {} => true,
        SenderBasisV1::Share { grant } => number(grant.share_revision) <= number(grant.policy_revision),
    };
    if request.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else if !valid_revision {
        Err(ProtocolError::InvalidIdentity)
    } else {
        match (&request.closing, &request.basis) {
            (SenderClosingV1::Channel { authority, watermark, .. }, _) if
                channel_authority_rule(authority, &request.channel, true) => Ok(*watermark),
            (SenderClosingV1::Share { revocation }, SenderBasisV1::Share { grant }) if
                grant_family_rule(&revocation.family, &grant.family, true) => Ok(revocation.watermark),
            _ => Err(ProtocolError::EvidenceMismatch),
        }
    }
}

pub open spec fn request_closing_rule(request: &SenderStopRequestV1, result: ProtocolResult<Generation>) -> bool {
    result == expected_closing(request)
}

pub open spec fn expected_request(
    request: &SenderStopRequestV1, expected: &SenderStopRequestV1, authenticated: &SenderIdentityV1,
) -> ProtocolResult<Generation> {
    if !sender_identities_match(&request.sender, authenticated, true) {
        Err(ProtocolError::AudienceMismatch)
    } else if !sender_request_rule(request, expected, true) {
        Err(ProtocolError::EvidenceMismatch)
    } else {
        expected_closing(request)
    }
}

pub open spec fn validate_request_rule(
    request: &SenderStopRequestV1, expected: &SenderStopRequestV1, authenticated: &SenderIdentityV1,
    result: ProtocolResult<Generation>,
) -> bool {
    result == expected_request(request, expected, authenticated)
}

pub open spec fn projected_receipt(receipt: &SenderStopReceiptV1) -> ReceiptEvidence<'_, SenderStopRequestV1> {
    ReceiptEvidence {
        protocol: receipt.protocol,
        request: &receipt.request,
        durable_watermark: receipt.durable_watermark,
        barrier_sequence: receipt.barrier_sequence,
        stop_sequence: receipt.stop_sequence,
        submitters_closed: receipt.submitters_closed,
        effects: &receipt.effects,
    }
}

pub open spec fn receipt_projection_rule(
    receipt: &SenderStopReceiptV1, evidence: ReceiptEvidence<'_, SenderStopRequestV1>,
) -> bool {
    evidence == projected_receipt(receipt)
}

pub open spec fn validate_receipt_rule(
    receipt: &SenderStopReceiptV1, expected: &SenderStopRequestV1, authenticated: &SenderIdentityV1,
    barrier: Generation, effects: &EffectJournalV1, result: ProtocolResult<()>,
) -> bool {
    if receipt.protocol != 1 {
        result == Err(ProtocolError::Unsupported)
    } else {
        match expected_request(&receipt.request, expected, authenticated) {
            Err(error) => result == Err(error),
            Ok(watermark) => stop_receipt_after_request(&projected_receipt(receipt), barrier, effects, watermark, result),
        }
    }
}

pub open spec fn receipt_replay_rule(receipt: &SenderStopReceiptV1, original: &SenderStopReceiptV1, equal: bool) -> bool {
    equal == (
        receipt.protocol == original.protocol
        && sender_request_rule(&receipt.request, &original.request, true)
        && decisions::same_receipt_evidence(&projected_receipt(receipt), &projected_receipt(original))
    )
}
}
