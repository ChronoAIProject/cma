use super::*;

// These slots come from the original streaming serializer for the fixtures below.
const CHANNEL_SLOT: &str = "b3904ad54e62f31455483c892e94f2d3a7f2ce979789af5b08bcf354330e1447";
const SHARE_SLOT: &str = "0944c4b0b4aac8c38d8dd7ea1856fc4cc6495ce4bac36a7387d72d5b4af45b06";

fn assert_literal_keys(key: fn(&SenderStopRequestV1) -> ProtocolResult<Digest>) {
    let channel = request_json();
    let share = replace(
        &replace(&channel, "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    let channel_with_share_basis = replace(&channel, "/basis", share_basis());
    for (wire, expected) in [
        (channel.clone(), CHANNEL_SLOT),
        (channel_with_share_basis, CHANNEL_SLOT),
        (share.clone(), SHARE_SLOT),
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
    for (wire, operation, slot, watermark) in [
        (channel, "/closing/operation_id", CHANNEL_SLOT, 7),
        (share, "/closing/revocation/operation_id", SHARE_SLOT, 8),
    ] {
        let retained = request(wire.clone());
        let slot = Digest::new(slot).unwrap();
        assert_eq!(legacy_original_key(&retained), Ok(slot.clone()));
        assert_eq!(retained.original_key(), Ok(slot.clone()));
        let admitted = retained.validate_for(&retained, &retained.sender);
        assert_eq!(admitted, legacy_sender_stop::closing_watermark(&retained));
        assert_eq!(admitted, Ok(generation(watermark)));

        let changed_operation = request(replace(&wire, operation, json!(D3)));
        assert_eq!(legacy_original_key(&changed_operation), Ok(slot.clone()));
        assert_eq!(changed_operation.original_key(), Ok(slot.clone()));
        assert_eq!(
            changed_operation.validate_for(&retained, &retained.sender),
            Err(EvidenceMismatch)
        );

        let restarted = request(replace(&wire, "/sender/boot", json!("different boot")));
        assert_eq!(legacy_original_key(&restarted), Ok(slot.clone()));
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
    for (wire, baseline, changes) in [
        (
            &channel,
            CHANNEL_SLOT,
            &[
                (
                    "/channel/issuer",
                    Some("/closing/authority/issuer"),
                    json!(D2),
                    "1019b8e0d406570c0f5ae2e05b8ba4194def29afe3c1fd12af7aac471976d691",
                ),
                (
                    "/channel/record_incarnation",
                    Some("/closing/authority/record_incarnation"),
                    json!(D3),
                    "4b0e97ec3711ab6a95e1d6dcc19730ad4bd3a6e3bc1ba3332b91a32f139ec4b8",
                ),
                (
                    "/channel/owner_subject",
                    Some("/closing/authority/owner_subject"),
                    json!(D1),
                    "4ab9305dc48e9c10bcf2c64ee6da23308d1155df5c9ee53de45457a5fd5db7ec",
                ),
                (
                    "/channel/generation",
                    Some("/closing/authority/generation"),
                    json!(0x0102030405060708u64),
                    "95d256b023ec640cfd6019439696cde41008e47a7075b7a315f3eb8f0f1ffaf9",
                ),
                (
                    "/closing/watermark",
                    None,
                    json!(0x0706050403020100u64),
                    "1c3939c56995b19448efc634335890de26144cdfb9a47f031be9479e2490de6d",
                ),
            ][..],
        ),
        (
            &share,
            SHARE_SLOT,
            &[
                (
                    "/channel/issuer",
                    None,
                    json!(D2),
                    "3207fded1777425158336010760c7d9835394d82c8bf39e05f33272d004984ae",
                ),
                (
                    "/basis/grant/family/origin",
                    Some("/closing/revocation/family/origin"),
                    json!(D1),
                    "3e3d12636c43788e4d73f761baebb5dbe031f0ecbbfe770e5e04327b1dc858b1",
                ),
                (
                    "/basis/grant/family/share_id",
                    Some("/closing/revocation/family/share_id"),
                    json!(" Share:乙 "),
                    "3ca5fd4fae83faf79795f24dd8b92a2f7a75fb80b2535ebac6c043e705c74f57",
                ),
                (
                    "/basis/grant/family/generation",
                    Some("/closing/revocation/family/generation"),
                    json!(0x0102030405060708u64),
                    "15f75f926b23299b4d18a8ed1f182b33def260aeadec8fecfae839a0068136b1",
                ),
                (
                    "/closing/revocation/watermark",
                    None,
                    json!(0x0706050403020100u64),
                    "fa5211ad59d0cb437a2e0f5cbb234bf013d34683066c52d3206a01f8af274d6c",
                ),
            ][..],
        ),
    ] {
        let original = request(wire.clone());
        let original_key = original.original_key().unwrap();
        assert_eq!(original_key.as_str(), baseline);
        assert_eq!(legacy_original_key(&original), Ok(original_key));
        for (path, binding, value, expected) in changes {
            let mut changed = replace(wire, path, value.clone());
            if let Some(binding) = binding {
                changed = replace(&changed, binding, value.clone());
            }
            let changed = request(changed);
            let actual = changed.original_key().unwrap();
            assert_eq!(actual.as_str(), *expected, "{path}");
            assert_ne!(actual.as_str(), baseline, "{path}");
            assert_eq!(legacy_original_key(&changed), Ok(actual), "{path}");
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
    let mut lost_ack = retained.clone();
    lost_ack.registration = Digest::new(&"c".repeat(64)).unwrap();
    for (retained, expected) in [
        (
            retained,
            "7657438d5bb1b1f81046d6eb8fb307cbb32f86607cc6a803f49ff09232694feb",
        ),
        (
            lost_ack,
            "f5018e278a1affa9343ab60491b1d51f9b38f129e1e48604ae9cce9efaa295d4",
        ),
    ] {
        let expected = Digest::new(expected).unwrap();
        assert_eq!(legacy_original_key(&retained), Ok(expected.clone()));
        assert_eq!(retained.original_key(), Ok(expected.clone()));
        let replay: SenderStopRequestV1 =
            serde_json::from_slice(&serde_json::to_vec(&retained).unwrap()).unwrap();
        assert_eq!(legacy_original_key(&replay), Ok(expected.clone()));
        assert_eq!(replay.original_key(), Ok(expected));
        assert_eq!(
            replay.validate_for(&retained, &retained.sender),
            Ok(generation(2))
        );
    }
}
