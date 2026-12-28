use cma_resource_execution_protocol::sender::{ChannelOwnerKindV1, SenderClosingV1};

verus! {

pub fn check_key_identity_bytes(value: &OpaqueId) {
    let bytes = opaque_id(value);
    assert(bytes@ == key_id_bytes(value)); // checks key_id_bytes_result with check_key_identity_bytes in share_key_frames_a_maximum_length_utf8_identifier
    let empty: &[u8] = &[];
    proof { reveal_id_byte_examples(value, bytes, empty); }
}

pub fn check_key_digest_bytes(value: &Digest) {
    let bytes = digest(value);
    assert(bytes@ == key_digest_bytes(value)); // checks key_digest_bytes_result with check_key_digest_bytes in original_key_contract
}

proof fn reveal_id_byte_examples(value: &OpaqueId, bytes: &[u8], empty: &[u8])
    requires bytes@ == key_id_bytes(value), empty@.len() == 0,
{
    let utf8 = seq![b' ', 0xe7u8, 0x94u8, 0xb2u8, b' '];
    assert(utf8.len() == 5);
    assert(key_id_bytes(value) == utf8 ==> bytes@ == utf8);
    assert(key_id_bytes(value) == utf8 ==> !key_id_bytes_result(value, empty));
}

pub fn check_key_number(value: u64) {
    let bytes = key_number_bytes(value);
    assert(bytes == [(value >> 56) as u8, (value >> 48) as u8, (value >> 40) as u8, (value >> 32) as u8, (value >> 24) as u8, (value >> 16) as u8, (value >> 8) as u8, value as u8]); // checks key_number_encoding with check_key_number in original_key_parity::production_serializer_pins_keys_and_refusal_order
    let ghost (a, b, c, d, e, f, g, h) = (
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    );
    assert(value == (((a as u64) << 56) | ((b as u64) << 48) | ((c as u64) << 40)
        | ((d as u64) << 32) | ((e as u64) << 24) | ((f as u64) << 16)
        | ((g as u64) << 8) | h as u64)) by(bit_vector)
        requires
            a == (value >> 56) as u8,
            b == (value >> 48) as u8,
            c == (value >> 40) as u8,
            d == (value >> 32) as u8,
            e == (value >> 24) as u8,
            f == (value >> 16) as u8,
            g == (value >> 8) as u8,
            h == value as u8;
}

pub fn check_key_share_length(length: usize) {
    let result = key_share_length(length);
    let ghost n = length as u64;
    let ghost expected = if (length as int) >= 4294967296 {
        Err(ProtocolError::InvalidIdentity)
    } else {
        Ok([(n >> 24) as u8, (n >> 16) as u8, (n >> 8) as u8, n as u8])
    };
    assert(result == expected); // checks key_share_length_result with check_key_share_length in share_key_frames_a_maximum_length_utf8_identifier
}

proof fn check_key_integer_examples() {
    assert(key_number_encoding(0, [0, 0, 0, 0, 0, 0, 0, 0])) by(compute);
    assert({
        &&& ((0x0102030405060708u64 >> 56) as u8) == 1u8
        &&& ((0x0102030405060708u64 >> 48) as u8) == 2u8
        &&& ((0x0102030405060708u64 >> 40) as u8) == 3u8
        &&& ((0x0102030405060708u64 >> 32) as u8) == 4u8
        &&& ((0x0102030405060708u64 >> 24) as u8) == 5u8
        &&& ((0x0102030405060708u64 >> 16) as u8) == 6u8
        &&& ((0x0102030405060708u64 >> 8) as u8) == 7u8
        &&& (0x0102030405060708u64 as u8) == 8u8
    }) by(bit_vector);
    assert(key_number_encoding(0x0102030405060708, [1, 2, 3, 4, 5, 6, 7, 8]));
    assert(key_share_length_result(128, Ok([0, 0, 0, 128]))) by(compute);
    assert({
        &&& ((4294967295u64 >> 24) as u8) == 255u8
        &&& ((4294967295u64 >> 16) as u8) == 255u8
        &&& ((4294967295u64 >> 8) as u8) == 255u8
        &&& (4294967295u64 as u8) == 255u8
    }) by(bit_vector);
    assert(key_share_length_result(4294967295, Ok([255, 255, 255, 255])));
}

proof fn check_key_length_overflow(length: usize)
    requires (length as int) == 4294967296,
{
    assert(key_share_length_result(length, Err(ProtocolError::InvalidIdentity)));
    assert(!key_share_length_result(length, Ok([0, 0, 0, 0])));
}

pub fn check_key_nibble(byte: u8) {
    let result = decode_key_nibble(byte);
    let ghost expected = if 47 < byte < 58 {
        Ok((byte - 48) as u8)
    } else if 96 < byte < 103 {
        Ok((byte - 87) as u8)
    } else {
        Err(ProtocolError::InvalidIdentity)
    };
    assert(result == expected); // checks key_nibble_result with check_key_nibble in original_key_contract
}

proof fn check_key_nibble_examples() {
    assert(key_nibble_result(47, Err(ProtocolError::InvalidIdentity)));
    assert(key_nibble_result(48, Ok(0)));
    assert(key_nibble_result(57, Ok(9)));
    assert(key_nibble_result(58, Err(ProtocolError::InvalidIdentity)));
    assert(key_nibble_result(65, Err(ProtocolError::InvalidIdentity)));
    assert(key_nibble_result(96, Err(ProtocolError::InvalidIdentity)));
    assert(key_nibble_result(97, Ok(10)));
    assert(key_nibble_result(102, Ok(15)));
    assert(key_nibble_result(103, Err(ProtocolError::InvalidIdentity)));
}

pub fn check_key_pair(high: u8, low: u8) {
    let result = decode_key_pair(high, low);
    let ghost expected = match (key_nibble(high), key_nibble(low)) {
        (Some(a), Some(b)) => Ok((a * 16 + b) as u8),
        _ => Err(ProtocolError::InvalidIdentity),
    };
    assert(result == expected); // checks key_pair_result with check_key_pair in original_key_contract
}

proof fn check_key_pair_examples() {
    assert(key_pair_result(b'0', b'f', Ok(15))) by(compute);
    assert(key_pair_result(b'f', b'0', Ok(240))) by(compute);
    assert(key_pair_result(b'0', b'g', Err(ProtocolError::InvalidIdentity))) by(compute);
}

pub fn check_key_digest(text: &[u8]) {
    let result = decode_key_digest(text);
    let ghost bad_pair = exists|i: int| 0 <= i < 32
        && (#[trigger] key_pair(text@[2 * i], text@[2 * i + 1])).is_none();
    let ghost expected = if text.len() != 64 || bad_pair {
        result == Err(ProtocolError::InvalidIdentity)
    } else {
        result.is_ok()
            && key_pair(text@[0], text@[1]) == Some(result->Ok_0@[0])
            && key_pair(text@[62], text@[63]) == Some(result->Ok_0@[31])
    };
    assert(expected); // checks key_digest_result with check_key_digest in share_key_frames_a_maximum_length_utf8_identifier
}

pub fn check_key_digest_edges(low: &[u8; 63], exact: &[u8; 64], high: &[u8; 65]) {
    assert(key_digest_result(low@, Err(ProtocolError::InvalidIdentity)));
    assert(key_digest_result(high@, Err(ProtocolError::InvalidIdentity)));
    assert(key_digest_text_valid(exact@) ==> !key_digest_result(exact@, Err(ProtocolError::InvalidIdentity)));
}

pub fn check_key_frame(
    watermark: ProtocolResult<Generation>, issuer: &Digest, registration: &Digest, closing: &SenderClosingV1,
) {
    let actual = encode_key(watermark, issuer, registration, closing);
    let ghost expected = match (watermark, &actual) {
        (Err(wanted), Err(got)) => wanted == *got,
        (Ok(watermark), Ok(frame)) => {
            &&& key_digest_prefix(key_digest_bytes(issuer), frame.channel_issuer, 32)
            &&& key_digest_prefix(key_digest_bytes(registration), frame.registration, 32)
            &&& key_number_encoding(number(watermark), frame.watermark)
            &&& match (closing, &frame.closing) {
                (
                    SenderClosingV1::Channel { authority, .. },
                    KeyClosingFrame::Channel {
                        issuer: raw_issuer, record_incarnation: raw_record, owner_kind: raw_kind,
                        owner_subject: raw_subject, generation: raw_generation,
                    },
                ) => {
                    &&& key_digest_prefix(key_digest_bytes(&authority.issuer), *raw_issuer, 32)
                    &&& key_digest_prefix(key_digest_bytes(&authority.record_incarnation), *raw_record, 32)
                    &&& key_digest_prefix(key_digest_bytes(&authority.owner_subject), *raw_subject, 32)
                    &&& match authority.owner_kind {
                        ChannelOwnerKindV1::Person => *raw_kind == [1u8],
                        ChannelOwnerKindV1::Organization => *raw_kind == [2u8],
                    }
                    &&& key_number_encoding(number(authority.generation), *raw_generation)
                },
                (
                    SenderClosingV1::Share { revocation },
                    KeyClosingFrame::Share { origin: raw_origin, length, id: raw_id, generation: raw_generation },
                ) => {
                    &&& key_digest_prefix(key_digest_bytes(&revocation.family.origin), *raw_origin, 32)
                    &&& raw_id@ == key_id_bytes(&revocation.family.share_id)
                    &&& key_share_length_result(raw_id@.len() as usize, Ok(*length))
                    &&& key_number_encoding(number(revocation.family.generation), *raw_generation)
                },
                _ => false,
            }
        },
        (Ok(_), Err(got)) => *got == ProtocolError::InvalidIdentity && (
            !key_digest_text_valid(key_digest_bytes(issuer)) || !key_digest_text_valid(key_digest_bytes(registration))
            || match closing {
                SenderClosingV1::Channel { authority, .. } =>
                    !key_digest_text_valid(key_digest_bytes(&authority.issuer))
                        || !key_digest_text_valid(key_digest_bytes(&authority.record_incarnation))
                        || !key_digest_text_valid(key_digest_bytes(&authority.owner_subject)),
                SenderClosingV1::Share { revocation } =>
                    key_id_bytes(&revocation.family.share_id).len() >= 4294967296
                        || !key_digest_text_valid(key_digest_bytes(&revocation.family.origin)),
            }
        ),
        _ => false,
    };
    assert(expected); // checks key_frame_result with check_key_frame in original_key_parity::production_serializer_pins_keys_and_refusal_order
}

pub fn check_key_segments(frame: &KeyFrame<'_>) {
    let actual = key_segments(frame);
    let ghost expected_domain = seq![
        b'c', b'm', b'a', b'e', b'g', b'.', b's', b'e', b'n', b'd', b'e', b'r', b'-', b's', b't',
        b'o', b'p', b'.', b'k', b'e', b'y', 0u8, 1u8,
    ];
    let ghost expected = match (&frame.closing, &actual) {
        (
            KeyClosingFrame::Channel { issuer, record_incarnation, owner_kind, owner_subject, generation },
            KeySegments::Channel(chunks),
        ) => {
            &&& chunks@[0]@ =~= expected_domain
            &&& chunks@[3]@ =~= seq![1u8]
            &&& (chunks@[1]@, chunks@[2]@, chunks@[4]@, chunks@[5]@,
                 chunks@[6]@, chunks@[7]@, chunks@[8]@, chunks@[9]@)
                == (frame.channel_issuer@, frame.registration@, issuer@, record_incarnation@,
                    owner_kind@, owner_subject@, generation@, frame.watermark@)
        },
        (
            KeyClosingFrame::Share { origin, length, id, generation },
            KeySegments::Share(chunks),
        ) => {
            &&& chunks@[0]@ =~= expected_domain
            &&& chunks@[3]@ =~= seq![2u8]
            &&& (chunks@[1]@, chunks@[2]@, chunks@[4]@, chunks@[5]@,
                 chunks@[6]@, chunks@[7]@, chunks@[8]@)
                == (frame.channel_issuer@, frame.registration@, origin@, length@,
                    id@, generation@, frame.watermark@)
        },
        _ => false,
    };
    assert(expected); // checks key_segment_order with check_key_segments in original_key_contract
}

}
