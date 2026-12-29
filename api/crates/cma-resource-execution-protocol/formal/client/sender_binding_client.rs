use cma_resource_execution_protocol::sender::{
    ChannelAuthorityV1, SenderBasisV1, SenderStopRequestV1, SenderStopReceiptV1,
};

verus! {
pub fn check_authority_binding(left: &ChannelAuthorityV1, right: &ChannelAuthorityV1) {
    let actual = same_channel_authority(left, right);
    let ghost evidence = (number(left.generation), digest_text(&left.issuer), left.owner_kind,
        digest_text(&left.owner_subject), digest_text(&left.record_incarnation));
    let ghost retained = (number(right.generation), digest_text(&right.issuer), right.owner_kind,
        digest_text(&right.owner_subject), digest_text(&right.record_incarnation));
    assert(actual == (evidence == retained)); // checks channel_authority_rule with check_authority_binding in closing_selection_uses_the_bound_family_or_authority
}

pub fn check_family_binding(left: &GrantFamilyKey, right: &GrantFamilyKey) {
    let actual = same_grant_family(left, right);
    let ghost left_key = (number(left.generation), opaque_id_text(&left.share_id), digest_text(&left.origin));
    let ghost right_key = (number(right.generation), opaque_id_text(&right.share_id), digest_text(&right.origin));
    assert(actual == (left_key == right_key)); // checks grant_family_rule with check_family_binding in closing_selection_uses_the_bound_family_or_authority
}

pub fn check_basis_binding(left: &SenderBasisV1, right: &SenderBasisV1) {
    let actual = same_sender_basis(left, right);
    let ghost matches = match (left, right) {
        (SenderBasisV1::Owner {}, SenderBasisV1::Owner {}) => true,
        (SenderBasisV1::Share { grant: a }, SenderBasisV1::Share { grant: b }) =>
            sender_basis_rule(left, right, true) && a.capability == b.capability,
        _ => false,
    };
    assert(actual == matches); // checks sender_basis_rule with check_basis_binding in replay_contract
}

pub fn check_closing_binding_pairs(left: &SenderClosingV1, right: &SenderClosingV1) {
    let actual = same_sender_closing(left, right);
    let ghost matches = match (left, right) {
        (SenderClosingV1::Channel { operation_id: a, .. }, SenderClosingV1::Channel { operation_id: b, .. }) =>
            sender_closing_rule(left, right, true) && digest_text(a) == digest_text(b),
        (SenderClosingV1::Share { revocation: a }, SenderClosingV1::Share { revocation: b }) =>
            sender_closing_rule(left, right, true) && digest_text(&a.operation_id) == digest_text(&b.operation_id),
        _ => false,
    };
    assert(actual == matches); // checks sender_closing_rule with check_closing_binding_pairs in replay_contract
}

pub fn check_sender_request(left: &SenderStopRequestV1, right: &SenderStopRequestV1) {
    let actual = same_request(left, right);
    let ghost expected = sender_request_rule(right, left, true);
    assert(actual == (expected && digest_text(&left.registration) == digest_text(&right.registration))); // checks sender_request_rule with check_sender_request in replay_contract
}

pub fn check_concrete_closing(request: &SenderStopRequestV1) {
    let actual = closing_watermark(request);
    let ghost expected = expected_closing(request);
    assert(actual == expected && (request.protocol != 1 ==> actual == Err(ProtocolError::Unsupported))); // checks request_closing_rule with check_concrete_closing in request_contract
}

pub fn check_concrete_request(
    request: &SenderStopRequestV1, retained: &SenderStopRequestV1, authenticated: &SenderIdentityV1,
) {
    let actual = request.validate_for(retained, authenticated);
    let ghost expected = if !sender_identities_match(&request.sender, authenticated, true) {
        Err(ProtocolError::AudienceMismatch)
    } else if sender_request_rule(retained, request, true) {
        expected_closing(request)
    } else {
        Err(ProtocolError::EvidenceMismatch)
    };
    assert(actual == expected); // checks validate_request_rule with check_concrete_request in request_refusal_order_preserves_closing_result
}

pub fn check_receipt_projection(receipt: &SenderStopReceiptV1) {
    let projected = evidence(receipt);
    assert(projected.protocol == receipt.protocol && projected.request == &receipt.request && projected.effects == &receipt.effects && projected.durable_watermark == receipt.durable_watermark && projected.barrier_sequence == receipt.barrier_sequence && projected.stop_sequence == receipt.stop_sequence && projected.submitters_closed == receipt.submitters_closed); // checks receipt_projection_rule with check_receipt_projection in receipt_contract
}

pub fn check_concrete_receipt(
    receipt: &SenderStopReceiptV1, retained: &SenderStopRequestV1, authenticated: &SenderIdentityV1,
    barrier: Generation, effects: &EffectJournalV1,
) {
    let actual = receipt.validate_for(retained, authenticated, barrier, effects);
    let ghost expected = if receipt.protocol != 1 {
        Err(ProtocolError::Unsupported)
    } else {
        match expected_request(&receipt.request, retained, authenticated) {
            Err(error) => Err(error),
            Ok(watermark) => {
                if receipt.effects.high_water < 0x8000_0000_0000_0000
                    && (receipt.effects.unresolved_count as int) <= (receipt.effects.high_water as int)
                    && number(receipt.durable_watermark) == number(watermark)
                    && number(receipt.barrier_sequence) == number(barrier)
                    && number(receipt.stop_sequence) > number(barrier) && receipt.submitters_closed
                    && effect_journals_match(&receipt.effects, effects, true)
                { Ok(()) } else { Err(ProtocolError::EvidenceMismatch) }
            },
        }
    };
    assert(actual == expected); // checks validate_receipt_rule with check_concrete_receipt in receipt_refusal_order_preserves_request_result
}

pub fn check_concrete_replay(left: &SenderStopReceiptV1, right: &SenderStopReceiptV1) {
    let actual = left.is_exact_replay_of(right);
    let ghost expected = sender_request_rule(&right.request, &left.request, true)
        && effect_journals_match(&left.effects, &right.effects, true)
        && (left.protocol, number(left.stop_sequence), number(left.barrier_sequence), number(left.durable_watermark), left.submitters_closed)
            == (right.protocol, number(right.stop_sequence), number(right.barrier_sequence), number(right.durable_watermark), right.submitters_closed);
    assert(actual == expected); // checks receipt_replay_rule with check_concrete_replay in replay_contract
}

pub fn check_request_key_projection(request: &SenderStopRequestV1) {
    let frame = request_key_frame(request);
    assert(key_frame_result(expected_closing(request), &request.channel.issuer, &request.registration, &request.closing, frame)); // checks request_key_frame_rule with check_request_key_projection in original_key_parity::production_serializer_pins_keys_and_refusal_order
}
}
