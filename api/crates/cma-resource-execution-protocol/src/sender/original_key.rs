use super::{ChannelOwnerKindV1, SenderClosingV1, SenderStopRequestV1};
use crate::identity::bytes;
use crate::{Digest, Generation, ProtocolError, ProtocolResult};
use sha2::{Digest as _, Sha256};

mod domain;
use domain::ORIGINAL_KEY_V1_DOMAIN;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("original_key_spec.rs");

impl SenderStopRequestV1 {
    /// Derive the stable slot for this registration and closing watermark.
    /// The full request and authenticated sender must still match before use.
    // formal: core — Hash the checked request frame in the existing sender-stop domain. | serialization | The encoder proves field selection and a refusal before hashing. | sender::original_key::request_key_frame
    pub fn original_key(&self) -> ProtocolResult<Digest> {
        hash_key_frame(ORIGINAL_KEY_V1_DOMAIN, &request_key_frame(self)?)
    }
}

// Rule — Key framing uses the validated closing watermark, issuer and registration from this request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_key_frame_rule(request, result)))]
pub fn request_key_frame(request: &SenderStopRequestV1) -> ProtocolResult<KeyFrame<'_>> {
    encode_key(
        super::binding::closing_watermark(request),
        &request.channel.issuer,
        &request.registration,
        &request.closing,
    )
}

// formal: core — Pass the canonical frame's segments to the existing digest library in order. | serialization | Pass the domain and frame unchanged to the segment rule. Initialize once, write each segment once in the returned order, then finalize, format and validate the digest. | sender::original_key::key_segments
fn hash_key_frame(domain: &[u8], frame: &KeyFrame<'_>) -> ProtocolResult<Digest> {
    let mut hash = Sha256::new();
    let segments = key_segments(domain, frame);
    let chunks: &[&[u8]] = match &segments {
        KeySegments::Channel(chunks) => chunks,
        KeySegments::Share(chunks) => chunks,
    };
    for &chunk in chunks {
        hash.update(chunk);
    }
    Digest::new(&format!("{:x}", hash.finalize()))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyFrame<'a> {
    pub channel_issuer: [u8; 32],
    pub registration: [u8; 32],
    pub closing: KeyClosingFrame<'a>,
    pub watermark: [u8; 8],
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyClosingFrame<'a> {
    Channel {
        issuer: [u8; 32],
        record_incarnation: [u8; 32],
        owner_kind: [u8; 1],
        owner_subject: [u8; 32],
        generation: [u8; 8],
    },
    Share {
        origin: [u8; 32],
        length: [u8; 4],
        id: &'a [u8],
        generation: [u8; 8],
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeySegments<'a> {
    Channel([&'a [u8]; 10]),
    Share([&'a [u8]; 9]),
}

// Rule — Forward the closing refusal first or encode every canonical field of the selected closing form.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_frame_result(watermark, channel_issuer, registration, closing, result)))]
pub fn encode_key<'a>(
    watermark: ProtocolResult<Generation>,
    channel_issuer: &Digest,
    registration: &Digest,
    closing: &'a SenderClosingV1,
) -> ProtocolResult<KeyFrame<'a>> {
    let watermark = watermark?;
    let channel_issuer = decode_key_digest(bytes::digest(channel_issuer))?;
    let registration = decode_key_digest(bytes::digest(registration))?;
    let closing = match closing {
        SenderClosingV1::Channel { authority, .. } => KeyClosingFrame::Channel {
            issuer: decode_key_digest(bytes::digest(&authority.issuer))?,
            record_incarnation: decode_key_digest(bytes::digest(&authority.record_incarnation))?,
            owner_kind: [match authority.owner_kind {
                ChannelOwnerKindV1::Person => 1,
                ChannelOwnerKindV1::Organization => 2,
            }],
            owner_subject: decode_key_digest(bytes::digest(&authority.owner_subject))?,
            generation: key_number_bytes(authority.generation.get()),
        },
        SenderClosingV1::Share { revocation } => {
            let family = &revocation.family;
            let origin = decode_key_digest(bytes::digest(&family.origin))?;
            let id = bytes::opaque_id(&family.share_id);
            KeyClosingFrame::Share {
                origin,
                length: key_share_length(id.len())?,
                id,
                generation: key_number_bytes(family.generation.get()),
            }
        }
    };
    Ok(KeyFrame {
        channel_issuer,
        registration,
        closing,
        watermark: key_number_bytes(watermark.get()),
    })
}

// Rule — Emit the supplied domain unchanged, common digests, closing tag and fields, then the watermark in canonical order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_segment_order(domain@, frame, result)))]
pub fn key_segments<'a>(domain: &'a [u8], frame: &'a KeyFrame<'_>) -> KeySegments<'a> {
    match &frame.closing {
        KeyClosingFrame::Channel {
            issuer,
            record_incarnation,
            owner_kind,
            owner_subject,
            generation,
        } => KeySegments::Channel([
            domain,
            &frame.channel_issuer,
            &frame.registration,
            &[1],
            issuer,
            record_incarnation,
            owner_kind,
            owner_subject,
            generation,
            &frame.watermark,
        ]),
        KeyClosingFrame::Share {
            origin,
            length,
            id,
            generation,
        } => KeySegments::Share([
            domain,
            &frame.channel_issuer,
            &frame.registration,
            &[2],
            origin,
            length,
            id,
            generation,
            &frame.watermark,
        ]),
    }
}

// Rule — Encode the complete unsigned number in eight big-endian bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_number_encoding(value, result)))]
pub fn key_number_bytes(value: u64) -> [u8; 8] {
    let b7 = (value % 256) as u8;
    let value = value / 256;
    let b6 = (value % 256) as u8;
    let value = value / 256;
    let b5 = (value % 256) as u8;
    let value = value / 256;
    let b4 = (value % 256) as u8;
    let value = value / 256;
    let b3 = (value % 256) as u8;
    let value = value / 256;
    let b2 = (value % 256) as u8;
    let value = value / 256;
    let b1 = (value % 256) as u8;
    let b0 = (value / 256) as u8;
    [b0, b1, b2, b3, b4, b5, b6, b7]
}

// Rule — Frame the UTF-8 byte count as four big-endian bytes or refuse a count beyond the u32 domain.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_share_length_result(length, result)))]
pub fn key_share_length(length: usize) -> ProtocolResult<[u8; 4]> {
    if length > u32::MAX as usize {
        return Err(ProtocolError::InvalidIdentity);
    }
    let bytes = key_number_bytes(length as u64);
    Ok([bytes[4], bytes[5], bytes[6], bytes[7]])
}

// Rule — Decode a lowercase hexadecimal digit or refuse with InvalidIdentity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_nibble_result(byte, result)))]
pub fn decode_key_nibble(byte: u8) -> ProtocolResult<u8> {
    if byte.is_ascii_digit() {
        Ok(byte - b'0')
    } else if (b'a'..=b'f').contains(&byte) {
        Ok(byte - b'a' + 10)
    } else {
        Err(ProtocolError::InvalidIdentity)
    }
}

// Rule — Decode a digest pair with the first digit in the high nibble.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_pair_result(high, low, result)))]
pub fn decode_key_pair(high: u8, low: u8) -> ProtocolResult<u8> {
    let high = decode_key_nibble(high)?;
    let low = decode_key_nibble(low)?;
    Ok(16 * high + low)
}

// Rule — Decode exactly 32 consecutive lowercase hexadecimal pairs or refuse with InvalidIdentity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_digest_result(text@, result)))]
pub fn decode_key_digest(text: &[u8]) -> ProtocolResult<[u8; 32]> {
    if text.len() != 64 {
        return Err(ProtocolError::InvalidIdentity);
    }
    let mut bytes = [0u8; 32];
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= 32, text.len() == 64, key_digest_prefix(text@, bytes, index as int), key_pairs_valid(text@, index as int), decreases 32 - index))]
    while index < 32 {
        let offset = 2 * index;
        let byte = decode_key_pair(text[offset], text[offset + 1])?;
        bytes[index] = byte;
        index += 1;
    }
    Ok(bytes)
}

#[cfg(test)]
use super::SenderBasisV1;
#[cfg(test)]
mod legacy_sender_stop_test_support;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OpaqueId;
    use serde_json::json;

    #[test]
    fn key_conversions_preserve_bytes_and_exact_refusals() {
        assert_eq!(
            key_number_bytes(0x0102_0304_0506_0708),
            [1, 2, 3, 4, 5, 6, 7, 8],
        );
        assert_eq!(key_share_length(128), Ok([0, 0, 0, 128]));
        assert_eq!(key_share_length(u32::MAX as usize), Ok([255; 4]));
        if let Some(overflow) = (u32::MAX as usize).checked_add(1) {
            assert_eq!(
                key_share_length(overflow),
                Err(ProtocolError::InvalidIdentity)
            );
        }
        let text = b"000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        let expected: [u8; 32] = std::array::from_fn(|index| index as u8);
        assert_eq!(decode_key_digest(text), Ok(expected));
        let mut invalid = *text;
        invalid[63] = b'g';
        assert_eq!(
            decode_key_digest(&invalid),
            Err(ProtocolError::InvalidIdentity)
        );
        assert_eq!(
            decode_key_digest(&text[..63]),
            Err(ProtocolError::InvalidIdentity)
        );
        assert_eq!(
            decode_key_pair(b'F', b'0'),
            Err(ProtocolError::InvalidIdentity)
        );
    }

    #[test]
    fn keys_match_channel_and_share_canonical_vectors() {
        let issuer = "11".repeat(32);
        let channel = json!({
            "issuer": issuer, "record_incarnation": "33".repeat(32),
            "owner_kind": "person", "owner_subject": "44".repeat(32), "generation": 3,
        });
        let family = json!({"origin": "55".repeat(32), "share_id": "share:甲", "generation": 3});
        let operation_id = "66".repeat(32);
        let grant = json!({
            "family": family, "share_revision": 2, "policy_revision": 3,
            "target_ancestry": operation_id, "capability": "operate_agent", "actor": operation_id,
        });
        for (closing, basis, expected) in [
            (
                json!({"kind":"channel", "operation_id":operation_id, "authority":channel, "watermark":8}),
                json!({"kind":"owner"}),
                "19ecf9fe42c5326e00539ea5ae4ac9f723dbda2eb434421298ff626bfcb58fb3",
            ),
            (
                json!({"kind":"share","revocation":{"operation_id":operation_id,"family":family,"watermark":8}}),
                json!({"kind":"share","grant":grant}),
                "da2d7456ef197783b94c0936b313a82219b1d1fede522b823c54c26ffa228c3a",
            ),
        ] {
            let request: SenderStopRequestV1 = serde_json::from_value(json!({
                "protocol":1, "registration":"22".repeat(32),
                "sender":{"instance":"instance-a","incarnation":operation_id,"boot":"first"},
                "closing":closing, "channel":channel, "basis":basis,
                "source_consumer":operation_id, "custody":operation_id, "origin":operation_id,
                "credential_config":operation_id, "target":operation_id, "effect_id":"effect",
                "request_digest":operation_id,
            }))
            .unwrap();
            let key = request.original_key().unwrap();
            assert_eq!(key.as_str(), expected);
            assert_eq!(
                legacy_sender_stop_test_support::serialize(ORIGINAL_KEY_V1_DOMAIN, &request),
                Ok(key)
            );
            let mut stale = request.clone();
            stale.sender.boot = OpaqueId::new("second").unwrap();
            assert_eq!(
                stale.original_key().unwrap(),
                request.original_key().unwrap()
            );
            assert!(stale.validate_for(&request, &request.sender).is_err());

            match &mut stale.closing {
                SenderClosingV1::Channel { authority, .. } => {
                    authority.generation = authority.generation.successor().unwrap();
                }
                SenderClosingV1::Share { revocation } => {
                    revocation.family.generation =
                        revocation.family.generation.successor().unwrap();
                }
            }
            assert_eq!(stale.original_key(), Err(ProtocolError::EvidenceMismatch));
        }
    }

    #[test]
    fn segment_composition_uses_supplied_domain() {
        let channel = KeyFrame {
            channel_issuer: [1; 32],
            registration: [2; 32],
            closing: KeyClosingFrame::Channel {
                issuer: [3; 32],
                record_incarnation: [4; 32],
                owner_kind: [1],
                owner_subject: [5; 32],
                generation: [6; 8],
            },
            watermark: [7; 8],
        };
        let share = KeyFrame {
            closing: KeyClosingFrame::Share {
                origin: [3; 32],
                length: [0, 0, 0, 1],
                id: b"A",
                generation: [4; 8],
            },
            ..channel
        };
        for domain in [b"".as_slice(), &[9, 0, 255]] {
            let KeySegments::Channel(channel_chunks) = key_segments(domain, &channel) else {
                panic!("channel frame must produce channel segments");
            };
            let KeySegments::Share(share_chunks) = key_segments(domain, &share) else {
                panic!("share frame must produce share segments");
            };
            assert_eq!(channel_chunks[0], domain);
            assert_eq!(share_chunks[0], domain);
        }
    }
}
