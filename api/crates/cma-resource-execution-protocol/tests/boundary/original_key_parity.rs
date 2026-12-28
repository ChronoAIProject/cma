use super::*;
use sha2::{Digest as _, Sha256};

// The domain bytes are part of the existing slot representation.
const LEGACY_KEY_DOMAIN: [u8; 23] = [
    0x63, 0x6d, 0x61, 0x65, 0x67, 0x2e, 0x73, 0x65, 0x6e, 0x64, 0x65, 0x72, 0x2d, 0x73, 0x74, 0x6f,
    0x70, 0x2e, 0x6b, 0x65, 0x79, 0x00, 0x01,
];

// The original writer and closing check provide an independent before/after oracle.
fn legacy_original_key(request: &SenderStopRequestV1) -> ProtocolResult<Digest> {
    let watermark = legacy_watermark(request)?;
    let mut hash = Sha256::new();
    hash.update(LEGACY_KEY_DOMAIN);
    legacy_update_digest(&mut hash, &request.channel.issuer)?;
    legacy_update_digest(&mut hash, &request.registration)?;
    match &request.closing {
        SenderClosingV1::Channel { authority, .. } => {
            hash.update([1]);
            legacy_update_digest(&mut hash, &authority.issuer)?;
            legacy_update_digest(&mut hash, &authority.record_incarnation)?;
            hash.update([match authority.owner_kind {
                ChannelOwnerKindV1::Person => 1,
                ChannelOwnerKindV1::Organization => 2,
            }]);
            legacy_update_digest(&mut hash, &authority.owner_subject)?;
            hash.update(authority.generation.get().to_be_bytes());
        }
        SenderClosingV1::Share { revocation } => {
            hash.update([2]);
            legacy_update_digest(&mut hash, &revocation.family.origin)?;
            let id = revocation.family.share_id.as_str().as_bytes();
            let length = u32::try_from(id.len()).map_err(|_| ProtocolError::InvalidIdentity)?;
            hash.update(length.to_be_bytes());
            hash.update(id);
            hash.update(revocation.family.generation.get().to_be_bytes());
        }
    }
    hash.update(watermark.get().to_be_bytes());
    Digest::new(&format!("{:x}", hash.finalize()))
}

fn legacy_update_digest(hash: &mut Sha256, digest: &Digest) -> ProtocolResult<()> {
    let mut bytes = [0_u8; 32];
    for (byte, hex) in bytes
        .iter_mut()
        .zip(digest.as_str().as_bytes().chunks_exact(2))
    {
        let hex = std::str::from_utf8(hex).map_err(|_| ProtocolError::InvalidIdentity)?;
        *byte = u8::from_str_radix(hex, 16).map_err(|_| ProtocolError::InvalidIdentity)?;
    }
    hash.update(bytes);
    Ok(())
}

fn legacy_watermark(request: &SenderStopRequestV1) -> ProtocolResult<Generation> {
    if request.protocol != 1 {
        return Err(Unsupported);
    }
    if matches!(&request.basis, SenderBasisV1::Share { grant }
        if grant.share_revision > grant.policy_revision)
    {
        return Err(ProtocolError::InvalidIdentity);
    }
    match (&request.closing, &request.basis) {
        (
            SenderClosingV1::Channel {
                authority,
                watermark,
                ..
            },
            _,
        ) if authority == &request.channel => Ok(*watermark),
        (SenderClosingV1::Share { revocation }, SenderBasisV1::Share { grant })
            if revocation.family == grant.family =>
        {
            Ok(revocation.watermark)
        }
        _ => Err(EvidenceMismatch),
    }
}

fn assert_literal_keys(key: fn(&SenderStopRequestV1) -> ProtocolResult<Digest>) {
    let channel = request_json();
    let share = replace(
        &replace(&channel, "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    for (wire, expected) in [
        (
            channel.clone(),
            "b3904ad54e62f31455483c892e94f2d3a7f2ce979789af5b08bcf354330e1447",
        ),
        (
            share.clone(),
            "0944c4b0b4aac8c38d8dd7ea1856fc4cc6495ce4bac36a7387d72d5b4af45b06",
        ),
    ] {
        assert_eq!(key(&request(wire)).unwrap().as_str(), expected);
    }
    let mismatched = replace(&share, "/closing/revocation/family/origin", json!(D1));
    let reversed = replace(&mismatched, "/basis/grant/share_revision", json!(7));
    let wrong_version = replace(&reversed, "/protocol", json!(2));
    for (wire, expected) in [
        (mismatched, EvidenceMismatch),
        (reversed, ProtocolError::InvalidIdentity),
        (wrong_version, Unsupported),
        (
            replace(&share, "/basis", json!({"kind": "owner"})),
            EvidenceMismatch,
        ),
        (
            replace(&channel, "/closing/authority/issuer", json!(D2)),
            EvidenceMismatch,
        ),
    ] {
        assert_eq!(key(&request(wire)), Err(expected));
    }
}

#[test]
fn legacy_serializer_pins_keys_and_refusal_order() {
    assert_literal_keys(legacy_original_key);
}

#[test]
fn production_serializer_pins_keys_and_refusal_order() {
    assert_literal_keys(SenderStopRequestV1::original_key);
}

#[test]
fn retained_slot_keeps_exact_key_and_separate_admission() {
    let channel = request_json();
    let share = replace(
        &replace(&channel, "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    for (wire, operation) in [
        (channel, "/closing/operation_id"),
        (share, "/closing/revocation/operation_id"),
    ] {
        let retained = request(wire.clone());
        let slot = legacy_original_key(&retained).unwrap();
        assert_eq!(retained.original_key(), Ok(slot.clone()));
        assert_eq!(
            retained.validate_for(&retained, &retained.sender),
            legacy_watermark(&retained)
        );

        let changed_operation = request(replace(&wire, operation, json!(D3)));
        assert_eq!(changed_operation.original_key(), Ok(slot.clone()));
        assert_eq!(
            changed_operation.validate_for(&retained, &retained.sender),
            Err(EvidenceMismatch)
        );

        let restarted = request(replace(&wire, "/sender/boot", json!("different boot")));
        assert_eq!(restarted.original_key(), Ok(slot));
        assert_eq!(
            restarted.validate_for(&retained, &retained.sender),
            Err(AudienceMismatch)
        );
        assert_eq!(
            restarted.validate_for(&retained, &restarted.sender),
            Err(EvidenceMismatch)
        );
    }
}

#[test]
fn original_key_matches_legacy_for_each_selected_field() {
    let channel = request_json();
    let share = replace(
        &replace(&channel, "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    let channel_slot = legacy_original_key(&request(channel.clone())).unwrap();
    let share_slot = legacy_original_key(&request(share.clone())).unwrap();
    for (wire, baseline, changes) in [
        (
            &channel,
            &channel_slot,
            &[
                (
                    "/channel/issuer",
                    Some("/closing/authority/issuer"),
                    json!(D2),
                ),
                (
                    "/channel/record_incarnation",
                    Some("/closing/authority/record_incarnation"),
                    json!(D3),
                ),
                (
                    "/channel/owner_subject",
                    Some("/closing/authority/owner_subject"),
                    json!(D1),
                ),
                (
                    "/channel/generation",
                    Some("/closing/authority/generation"),
                    json!(0x0102030405060708u64),
                ),
                ("/closing/watermark", None, json!(0x0706050403020100u64)),
            ][..],
        ),
        (
            &share,
            &share_slot,
            &[
                ("/channel/issuer", None, json!(D2)),
                (
                    "/basis/grant/family/origin",
                    Some("/closing/revocation/family/origin"),
                    json!(D1),
                ),
                (
                    "/basis/grant/family/share_id",
                    Some("/closing/revocation/family/share_id"),
                    json!(" Share:乙 "),
                ),
                (
                    "/basis/grant/family/generation",
                    Some("/closing/revocation/family/generation"),
                    json!(0x0102030405060708u64),
                ),
                (
                    "/closing/revocation/watermark",
                    None,
                    json!(0x0706050403020100u64),
                ),
            ][..],
        ),
    ] {
        for (path, binding, value) in changes {
            let mut changed = replace(wire, path, value.clone());
            if let Some(binding) = binding {
                changed = replace(&changed, binding, value.clone());
            }
            let changed = request(changed);
            let expected = legacy_original_key(&changed).unwrap();
            assert_ne!(&expected, baseline, "{path}");
            assert_eq!(changed.original_key(), Ok(expected), "{path}");
        }
    }
}

#[test]
fn sender_stop_store_fixture_keeps_its_retained_slot() {
    // Keep the slot fields of the synthetic write and recovery fixture.
    let digest = "a".repeat(64);
    let channel = json!({
        "issuer": digest, "record_incarnation": digest, "owner_kind": "person",
        "owner_subject": digest, "generation": 1,
    });
    let retained = request(json!({
        "protocol": 1, "registration": digest,
        "sender": {"instance": "provider", "incarnation": digest, "boot": "original"},
        "closing": {"kind": "channel", "operation_id": digest, "authority": channel, "watermark": 2},
        "channel": channel, "basis": {"kind": "owner"},
        "source_consumer": digest, "custody": digest, "origin": digest, "credential_config": digest,
        "target": digest, "effect_id": "effect", "request_digest": digest,
    }));
    let expected =
        Digest::new("7657438d5bb1b1f81046d6eb8fb307cbb32f86607cc6a803f49ff09232694feb").unwrap();
    assert_eq!(legacy_original_key(&retained), Ok(expected.clone()));
    assert_eq!(retained.original_key(), Ok(expected.clone()));
    let replay: SenderStopRequestV1 =
        serde_json::from_slice(&serde_json::to_vec(&retained).unwrap()).unwrap();
    assert_eq!(replay.original_key(), Ok(expected));
    assert_eq!(
        replay.validate_for(&retained, &retained.sender),
        Ok(generation(2))
    );
}
