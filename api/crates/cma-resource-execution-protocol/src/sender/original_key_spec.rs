use crate::identity::bytes::{key_digest_bytes, key_id_bytes};
use crate::number;
use super::expected_closing;

verus! {

pub open spec fn four_byte_value(bytes: [u8; 4]) -> int {
    (((bytes@[0] as int * 256 + bytes@[1] as int) * 256 + bytes@[2] as int) * 256)
        + bytes@[3] as int
}

pub open spec fn key_number_encoding(value: u64, bytes: [u8; 8]) -> bool {
    let high = four_byte_value([bytes@[0], bytes@[1], bytes@[2], bytes@[3]]);
    let low = four_byte_value([bytes@[4], bytes@[5], bytes@[6], bytes@[7]]);
    high * 4_294_967_296 + low == value as int
}

pub open spec fn key_share_length_result(length: usize, result: ProtocolResult<[u8; 4]>) -> bool {
    if (length as int) <= 4_294_967_295 {
        result.is_ok() && four_byte_value(result->Ok_0) == length as int
    } else {
        result == Err(ProtocolError::InvalidIdentity)
    }
}

pub open spec fn key_nibble(byte: u8) -> Option<u8> {
    if 48 <= byte <= 57 {
        Some((byte - 48) as u8)
    } else if 97 <= byte <= 102 {
        Some((byte - 87) as u8)
    } else {
        None
    }
}

pub open spec fn key_nibble_result(byte: u8, result: ProtocolResult<u8>) -> bool {
    match key_nibble(byte) {
        Some(nibble) => result == Ok(nibble) && nibble <= 15,
        None => result == Err(ProtocolError::InvalidIdentity),
    }
}

pub open spec fn key_pair(high: u8, low: u8) -> Option<u8> {
    match (key_nibble(high), key_nibble(low)) {
        (Some(high), Some(low)) => Some((16 * high + low) as u8),
        _ => None,
    }
}

pub open spec fn key_pair_result(high: u8, low: u8, result: ProtocolResult<u8>) -> bool {
    match result {
        Ok(byte) => key_pair(high, low) == Some(byte),
        Err(error) => error == ProtocolError::InvalidIdentity && key_pair(high, low).is_none(),
    }
}

pub open spec fn key_digest_prefix(text: Seq<u8>, bytes: [u8; 32], end: int) -> bool {
    forall|i: int| 0 <= i < end ==> key_pair(text[2 * i], text[2 * i + 1]) == Some(#[trigger] bytes@[i])
}

pub open spec fn key_pairs_valid(text: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> (#[trigger] key_pair(text[2 * i], text[2 * i + 1])).is_some()
}

pub open spec fn key_digest_text_valid(text: Seq<u8>) -> bool {
    text.len() == 64 && key_pairs_valid(text, 32)
}

pub open spec fn key_digest_decoded(text: Seq<u8>, bytes: [u8; 32]) -> bool {
    key_digest_text_valid(text) && key_digest_prefix(text, bytes, 32)
}

pub open spec fn key_digest_result(text: Seq<u8>, result: ProtocolResult<[u8; 32]>) -> bool {
    match result {
        Ok(bytes) => key_digest_decoded(text, bytes),
        Err(error) => error == ProtocolError::InvalidIdentity && !key_digest_text_valid(text),
    }
}

pub open spec fn channel_key_frame(
    authority: &super::ChannelAuthorityV1,
    closing: KeyClosingFrame<'_>,
) -> bool {
    match closing {
        KeyClosingFrame::Channel {
            issuer: raw_issuer,
            record_incarnation: raw_record,
            owner_kind: raw_kind,
            owner_subject: raw_subject,
            generation: raw_generation,
        } => {
            &&& key_digest_prefix(key_digest_bytes(&authority.issuer), raw_issuer, 32)
            &&& key_digest_prefix(key_digest_bytes(&authority.record_incarnation), raw_record, 32)
            &&& key_digest_prefix(key_digest_bytes(&authority.owner_subject), raw_subject, 32)
            &&& raw_kind == [match authority.owner_kind {
                ChannelOwnerKindV1::Person => 1u8,
                ChannelOwnerKindV1::Organization => 2u8,
            }]
            &&& key_number_encoding(number(authority.generation), raw_generation)
        },
        KeyClosingFrame::Share { .. } => false,
    }
}

pub open spec fn share_key_frame(
    family: &crate::GrantFamilyKey, closing: KeyClosingFrame<'_>,
) -> bool {
    match closing {
        KeyClosingFrame::Share {
            origin: raw_origin, length, id: raw_id, generation: raw_generation,
        } => {
            &&& key_digest_prefix(key_digest_bytes(&family.origin), raw_origin, 32)
            &&& raw_id@ == key_id_bytes(&family.share_id)
            &&& key_share_length_result(raw_id@.len() as usize, Ok(length))
            &&& key_number_encoding(number(family.generation), raw_generation)
        },
        KeyClosingFrame::Channel { .. } => false,
    }
}

pub open spec fn key_closing_valid(closing: &SenderClosingV1) -> bool {
    match closing {
        SenderClosingV1::Channel { authority, .. } =>
            key_digest_text_valid(key_digest_bytes(&authority.issuer))
                && key_digest_text_valid(key_digest_bytes(&authority.record_incarnation))
                && key_digest_text_valid(key_digest_bytes(&authority.owner_subject)),
        SenderClosingV1::Share { revocation } =>
            key_digest_text_valid(key_digest_bytes(&revocation.family.origin))
                && key_id_bytes(&revocation.family.share_id).len() <= 4294967295,
    }
}

pub open spec fn request_key_frame_rule(request: &SenderStopRequestV1, result: ProtocolResult<KeyFrame<'_>>) -> bool {
    key_frame_result(expected_closing(request), &request.channel.issuer, &request.registration, &request.closing, result)
}

pub open spec fn key_frame_result(
    watermark: ProtocolResult<Generation>,
    channel_issuer: &Digest,
    registration: &Digest,
    closing: &SenderClosingV1,
    result: ProtocolResult<KeyFrame<'_>>,
) -> bool {
    match watermark {
        Err(error) => result == Err(error),
        Ok(watermark) => {
            let inputs_valid = key_digest_text_valid(key_digest_bytes(channel_issuer))
                && key_digest_text_valid(key_digest_bytes(registration)) && key_closing_valid(closing);
            match result {
                Err(error) => !inputs_valid && error == ProtocolError::InvalidIdentity,
                Ok(frame) => {
                    &&& inputs_valid
                    &&& key_digest_prefix(key_digest_bytes(channel_issuer), frame.channel_issuer, 32)
                    &&& key_digest_prefix(key_digest_bytes(registration), frame.registration, 32)
                    &&& key_number_encoding(number(watermark), frame.watermark)
                    &&& match closing {
                        SenderClosingV1::Channel { authority, .. } =>
                            channel_key_frame(authority, frame.closing),
                        SenderClosingV1::Share { revocation } =>
                            share_key_frame(&revocation.family, frame.closing),
                    }
                },
            }
        },
    }
}

pub open spec fn key_segment_order(
    domain: Seq<u8>,
    frame: &KeyFrame<'_>,
    segments: KeySegments<'_>,
) -> bool {
    match (frame.closing, segments) {
        (
            KeyClosingFrame::Channel {
                issuer, record_incarnation, owner_kind, owner_subject, generation,
            },
            KeySegments::Channel(chunks),
        ) => {
            &&& chunks@[0]@ == domain
            &&& chunks@[1]@ == frame.channel_issuer@
            &&& chunks@[2]@ == frame.registration@
            &&& chunks@[3]@ =~= seq![1u8]
            &&& chunks@[4]@ == issuer@
            &&& chunks@[5]@ == record_incarnation@
            &&& chunks@[6]@ == owner_kind@
            &&& chunks@[7]@ == owner_subject@
            &&& chunks@[8]@ == generation@
            &&& chunks@[9]@ == frame.watermark@
        },
        (
            KeyClosingFrame::Share { origin, length, id, generation },
            KeySegments::Share(chunks),
        ) => {
            &&& chunks@[0]@ == domain
            &&& chunks@[1]@ == frame.channel_issuer@
            &&& chunks@[2]@ == frame.registration@
            &&& chunks@[3]@ =~= seq![2u8]
            &&& chunks@[4]@ == origin@
            &&& chunks@[5]@ == length@
            &&& chunks@[6]@ == id@
            &&& chunks@[7]@ == generation@
            &&& chunks@[8]@ == frame.watermark@
        },
        _ => false,
    }
}

}
