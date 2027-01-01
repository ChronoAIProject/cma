use cma_resource_execution_protocol::{
    decode_message,
    sender::{
        ChannelAuthorityV1, ChannelOwnerKindV1, SenderBasisV1, SenderClosingV1, SenderIdentityV1,
        SenderStopReceiptV1, SenderStopRequestV1,
    },
    version, Digest, EffectJournalV1, Generation, GrantFamilyKey, GrantKey, OpaqueId,
    ProtectedCapability, ProtocolError,
    ProtocolError::{AudienceMismatch, EvidenceMismatch, Unsupported},
    ProtocolResult, RevocationKeyV1, MAX_MESSAGE_BYTES, PROTOCOL_VERSION,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

#[path = "../src/sender/original_key/legacy_sender_stop_test_support.rs"]
mod legacy_sender_stop;
#[path = "../src/sender/original_key/domain.rs"]
mod original_key_domain;
#[path = "boundary/original_key_parity.rs"]
mod original_key_parity;
#[path = "boundary/wire_serializer.rs"]
mod wire_serializer;

fn legacy_original_key(request: &SenderStopRequestV1) -> ProtocolResult<Digest> {
    legacy_sender_stop::serialize(original_key_domain::ORIGINAL_KEY_V1_DOMAIN, request)
}

#[test]
fn getters_preserve_exact_identity_text() {
    for text in [" Instance-É ", "  Boot-β  ", "a", r#" Id:\" "#] {
        let id = OpaqueId::new(text).unwrap();
        assert_eq!(id.as_str(), text);
        wire_serializer::check(&id, wire_serializer::Primitive::Text(text.into()));
    }
    let longest = "é".repeat(64);
    let id = OpaqueId::new(&longest).unwrap();
    assert_eq!(id.as_str(), longest);
    wire_serializer::check(&id, wire_serializer::Primitive::Text(longest));

    for text in [
        "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "0edcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
        "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210",
    ] {
        let digest = Digest::new(&String::from(text)).unwrap();
        let borrowed = digest.as_str();
        assert_eq!(borrowed, text);
        assert!(std::ptr::eq(borrowed, digest.as_str()));
        wire_serializer::check(&digest, wire_serializer::Primitive::Text(text.into()));

        let wire = serde_json::to_string(&digest).unwrap();
        assert_eq!(wire, format!("\"{text}\""));
        let decoded: Digest = serde_json::from_str(&wire).unwrap();
        assert_eq!(decoded.as_str(), text);
    }
}

#[test]
fn identity_traits_preserve_value_comparison_and_hash() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn hash(value: &impl Hash) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    fn check<T, V>(values: &[(T, V)])
    where
        T: Clone + Eq + Ord + Hash + std::fmt::Debug,
        V: Ord + Hash,
    {
        for (value, inner) in values {
            assert_eq!(Clone::clone(value), *value);
            assert_eq!(hash(value), hash(inner));
            for (other, other_inner) in values {
                assert_eq!(value == other, inner == other_inner);
                assert_eq!(value.cmp(other), inner.cmp(other_inner));
                assert_eq!(value.partial_cmp(other), inner.partial_cmp(other_inner));
            }
        }
    }

    let opaque_values = [" Id-A ", "Id-A", "id-a", "Id-A", "Id-B", "é"];
    check(&opaque_values.map(|inner| (OpaqueId::new(inner).unwrap(), inner)));
    let digest_values = [
        D1,
        D2,
        D1,
        "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcde0",
    ];
    check(&digest_values.map(|inner| (Digest::new(inner).unwrap(), inner)));
    let generations = [1, 2, 1, (1 << 32) + 1, MAX_GENERATION];
    check(&generations.map(|inner| (generation(inner), inner)));
}

#[test]
fn effect_journal_checks_high_water_and_unresolved_count() {
    for digit in ["1", "2"] {
        let digest = Digest::new(&digit.repeat(64)).unwrap();
        for (high_water, unresolved_count, expected) in [
            (0, 0, Ok(())),
            (0, 1, Err(EvidenceMismatch)),
            (1, 1, Ok(())),
            (1, 2, Err(EvidenceMismatch)),
            (4_294_967_294, u32::MAX, Err(EvidenceMismatch)),
            (4_294_967_295, u32::MAX, Ok(())),
            (4_294_967_296, u32::MAX, Ok(())),
            (9_223_372_036_854_775_807, 0, Ok(())),
            (9_223_372_036_854_775_808, 0, Err(EvidenceMismatch)),
            (u64::MAX, u32::MAX, Err(EvidenceMismatch)),
        ] {
            let journal = EffectJournalV1 {
                high_water,
                digest: digest.clone(),
                unresolved_count,
            };
            assert_eq!(
                journal.validate(),
                expected,
                "high_water={high_water}, unresolved_count={unresolved_count}, digest starts with {digit}"
            );
        }
    }
}

#[test]
fn sender_receipt_validates_effects_after_version_and_audience() {
    let digest = "3".repeat(64);
    let channel = json!({
        "issuer": digest, "record_incarnation": digest, "owner_kind": "person",
        "owner_subject": digest, "generation": 2,
    });
    let receipt: SenderStopReceiptV1 = serde_json::from_value(json!({
        "protocol": 1,
        "request": {
            "protocol": 1, "registration": digest,
            "sender": {"instance": "sender", "incarnation": digest, "boot": "boot"},
            "closing": {"kind": "channel", "operation_id": digest, "authority": channel, "watermark": 4},
            "channel": channel, "basis": {"kind": "owner"},
            "source_consumer": digest, "custody": digest, "origin": digest,
            "credential_config": digest, "target": digest, "effect_id": "effect", "request_digest": digest,
        },
        "durable_watermark": 4, "barrier_sequence": 5, "stop_sequence": 6,
        "submitters_closed": true,
        "effects": {"high_water": 1, "digest": digest, "unresolved_count": 1},
    }))
    .unwrap();
    let validate = |receipt: &SenderStopReceiptV1, sender| {
        receipt.validate_for(
            &receipt.request,
            sender,
            receipt.barrier_sequence,
            &receipt.effects,
        )
    };
    let sender = &receipt.request.sender;
    let mut wrong_sender = sender.clone();
    wrong_sender.boot = OpaqueId::new("other-boot").unwrap();
    assert_eq!(validate(&receipt, sender), Ok(()));

    for (high_water, unresolved_count) in [(1, 2), (9_223_372_036_854_775_808, 0)] {
        let mut invalid = receipt.clone();
        invalid.effects.high_water = high_water;
        invalid.effects.unresolved_count = unresolved_count;
        assert_eq!(validate(&invalid, sender), Err(EvidenceMismatch));
        assert_eq!(validate(&invalid, &wrong_sender), Err(AudienceMismatch));

        invalid.request.protocol = 2;
        assert_eq!(validate(&invalid, sender), Err(Unsupported));
        invalid.protocol = 2;
        assert_eq!(validate(&invalid, &wrong_sender), Err(Unsupported));
    }
}

#[test]
fn version_contract() {
    assert_eq!(PROTOCOL_VERSION, 1u32);
    for (value, expected) in [
        (0, Err(ProtocolError::Unsupported)),
        (1, Ok(())),
        (2, Err(ProtocolError::Unsupported)),
        (u32::MAX, Err(ProtocolError::Unsupported)),
    ] {
        let outcome: ProtocolResult<()> = version(value);
        assert_eq!(outcome, expected);
    }
}

#[test]
fn decode_contract() {
    assert_eq!(MAX_MESSAGE_BYTES, 32_768usize);
    for size in [32_767, 32_768] {
        let mut bytes = vec![b' '; size];
        bytes[0] = b'7';
        assert_eq!(decode_message::<u8>(&bytes), Ok(7));
        bytes[0] = b'x';
        assert_eq!(
            decode_message::<u8>(&bytes),
            Err(ProtocolError::InvalidIdentity)
        );
    }
    let mut larger = vec![b' '; 32_769];
    larger[0] = b'7';
    assert_eq!(decode_message::<u8>(&larger), Err(ProtocolError::Capacity));
    larger[0] = b'x';
    assert_eq!(decode_message::<u8>(&larger), Err(ProtocolError::Capacity));
    for bytes in [b"".as_slice(), b"\"7\"", b"256", b"7 8", b"7\xff"] {
        assert_eq!(
            decode_message::<u8>(bytes),
            Err(ProtocolError::InvalidIdentity)
        );
    }
    assert_eq!(decode_message::<u8>(b"\n\t7 "), Ok(7));
    assert_eq!(
        decode_message::<Value>(b"{\"protocol\":2}"),
        Ok(json!({"protocol":2}))
    );
}

#[test]
fn oversized_message_never_calls_the_caller_deserializer() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Debug, PartialEq, Eq)]
    struct Observed(u8);

    impl<'de> Deserialize<'de> for Observed {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            CALLS.fetch_add(1, Ordering::Relaxed);
            u8::deserialize(deserializer).map(Self)
        }
    }

    let mut bytes = vec![b' '; 32_768];
    bytes[0] = b'7';
    assert_eq!(decode_message::<Observed>(&bytes), Ok(Observed(7)));
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);

    bytes.push(b' ');
    assert_eq!(
        decode_message::<Observed>(&bytes),
        Err(ProtocolError::Capacity)
    );
    assert_eq!(CALLS.load(Ordering::Relaxed), 1);

    assert_eq!(
        decode_message::<Observed>(b"x"),
        Err(ProtocolError::InvalidIdentity)
    );
    assert_eq!(CALLS.load(Ordering::Relaxed), 2);
}

#[test]
fn generation_contract() {
    let last = 9_223_372_036_854_775_807;
    for value in [1, 2, 1 << 40, last - 1, last] {
        let generation = Generation::new(value).unwrap();
        assert_eq!(generation.get(), value);
        wire_serializer::check(&generation, wire_serializer::Primitive::Unsigned(value));
        assert_eq!(serde_json::to_value(generation).unwrap(), json!(value));
        assert_eq!(
            serde_json::from_value::<Generation>(json!(value)).unwrap(),
            generation
        );
        if value == last {
            assert_eq!(generation.successor(), Err(ProtocolError::InvalidIdentity));
        } else {
            assert_eq!(generation.successor().unwrap().get(), value + 1);
        }
    }
    for value in [0, last + 1, u64::MAX] {
        assert_eq!(Generation::new(value), Err(ProtocolError::InvalidIdentity));
        assert!(serde_json::from_value::<Generation>(json!(value)).is_err());
    }
    for invalid in [json!(-1), json!(1.5), json!("1"), json!(true), Value::Null] {
        assert!(serde_json::from_value::<Generation>(invalid).is_err());
    }
}

#[test]
fn digest_contract() {
    let mixed = "0123456789abcdef".repeat(4);
    for text in [mixed, "0".repeat(64), "f".repeat(64)] {
        let digest = Digest::new(&text).unwrap();
        assert_eq!(digest.as_str(), text);
        assert_eq!(serde_json::to_value(&digest).unwrap(), json!(text));
        assert_eq!(
            serde_json::from_value::<Digest>(json!(text)).unwrap(),
            digest
        );
    }
    for text in [
        String::new(),
        "a".repeat(63),
        "a".repeat(65),
        format!("{}G", "0".repeat(63)),
        format!("A{}", "0".repeat(63)),
        format!("{}g", "f".repeat(63)),
        format!("{}g{}", "f".repeat(31), "f".repeat(32)),
        format!("{}:", "f".repeat(63)),
        format!("{} ", "f".repeat(63)),
        format!("{}é", "f".repeat(62)),
    ] {
        assert_eq!(Digest::new(&text), Err(ProtocolError::InvalidIdentity));
        assert!(serde_json::from_value::<Digest>(json!(text)).is_err());
    }
}

const MAX_GENERATION: u64 = 9_223_372_036_854_775_807;
const D1: &str = "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
const D2: &str = "234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef1";
const D3: &str = "34567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef12";

fn generation(value: u64) -> Generation {
    Generation::new(value).unwrap()
}

fn channel_json() -> Value {
    json!({
        "issuer": D1, "record_incarnation": D2, "owner_kind": "organization",
        "owner_subject": D3, "generation": 3,
    })
}

fn family_json() -> Value {
    json!({"origin": D3, "share_id": " Share:甲 ", "generation": 4})
}

fn grant_json() -> Value {
    json!({
        "family": family_json(), "share_revision": 5, "policy_revision": 6,
        "target_ancestry": D2, "capability": "resolve_approval", "actor": D1,
    })
}

fn revocation_json() -> Value {
    json!({"operation_id": D1, "family": family_json(), "watermark": 8})
}

fn sender_json() -> Value {
    json!({"instance": "sender", "incarnation": D1, "boot": " First:甲 "})
}

fn journal_json() -> Value {
    json!({"high_water": 12, "digest": D2, "unresolved_count": 2})
}

fn channel_close() -> Value {
    json!({"kind": "channel", "operation_id": D2, "authority": channel_json(), "watermark": 7})
}

fn share_close() -> Value {
    json!({"kind": "share", "revocation": revocation_json()})
}

fn share_basis() -> Value {
    json!({"kind": "share", "grant": grant_json()})
}

fn request_json() -> Value {
    json!({
        "protocol": 1, "registration": D2, "sender": sender_json(),
        "closing": channel_close(), "channel": channel_json(), "basis": {"kind": "owner"},
        "source_consumer": D3, "custody": D2, "origin": D1, "credential_config": D3,
        "target": D2, "effect_id": " Effect:甲 ", "request_digest": D3,
    })
}

fn receipt_json() -> Value {
    json!({
        "protocol": 1, "request": request_json(), "durable_watermark": 7,
        "barrier_sequence": 21, "stop_sequence": 22, "submitters_closed": true,
        "effects": journal_json(),
    })
}

fn replace(wire: &Value, pointer: &str, value: Value) -> Value {
    let mut changed = wire.clone();
    *changed.pointer_mut(pointer).unwrap() = value;
    changed
}

fn parse<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

fn request(wire: Value) -> SenderStopRequestV1 {
    parse(wire)
}

fn receipt(wire: Value) -> SenderStopReceiptV1 {
    parse(wire)
}

fn check_own_binding(wire: Value) -> ProtocolResult<Generation> {
    let request = request(wire);
    request.validate_for(&request, &request.sender)
}

#[test]
fn sender_wire_records_require_their_exact_fields() {
    fn check<T: DeserializeOwned + Serialize>(wire: Value) {
        let decoded: T = parse(wire.clone());
        assert_eq!(serde_json::to_value(decoded).unwrap(), wire);

        let encoded = serde_json::to_string(&wire).unwrap();
        for field in wire.as_object().unwrap().keys() {
            let mut missing = wire.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<T>(missing).is_err(),
                "missing {field} in {wire}"
            );

            let duplicate = format!(
                "{{{}:{},{}",
                serde_json::to_string(field).unwrap(),
                wire[field.as_str()],
                &encoded[1..],
            );
            assert!(
                serde_json::from_str::<T>(&duplicate).is_err(),
                "duplicate {field} in {wire}"
            );
        }
        let mut unknown = wire.clone();
        unknown["unexpected"] = json!(true);
        assert!(
            serde_json::from_value::<T>(unknown).is_err(),
            "unexpected field accepted in {wire}"
        );
        if let Some(tag) = wire.get("kind").and_then(Value::as_str) {
            for wrong in [tag.to_uppercase(), format!(" {tag}"), format!("{tag} ")] {
                let changed = replace(&wire, "/kind", json!(wrong));
                assert!(serde_json::from_value::<T>(changed).is_err());
            }
        }
    }

    check::<GrantFamilyKey>(family_json());
    check::<GrantKey>(grant_json());
    check::<RevocationKeyV1>(revocation_json());
    check::<EffectJournalV1>(journal_json());
    check::<SenderIdentityV1>(sender_json());
    check::<ChannelAuthorityV1>(channel_json());
    check::<SenderBasisV1>(json!({"kind": "owner"}));
    check::<SenderBasisV1>(share_basis());
    check::<SenderClosingV1>(channel_close());
    check::<SenderClosingV1>(share_close());
    check::<SenderStopRequestV1>(request_json());
    check::<SenderStopRequestV1>(replace(
        &replace(&request_json(), "/basis", share_basis()),
        "/closing",
        share_close(),
    ));
    check::<SenderStopReceiptV1>(receipt_json());
    check::<SenderStopReceiptV1>(replace(&receipt_json(), "/submitters_closed", json!(false)));
}

#[test]
fn sender_stop_wire_preserves_request_and_receipt_bytes() {
    let channel = format!(
        concat!(
            r#"{{"issuer":"{0}","record_incarnation":"{1}","owner_kind":"organization","#,
            r#""owner_subject":"{2}","generation":3}}"#,
        ),
        D1, D2, D3,
    );
    let family = format!(r#"{{"origin":"{D3}","share_id":" Share:甲 ","generation":4}}"#);
    let channel_closing = format!(
        r#"{{"kind":"channel","operation_id":"{D2}","authority":{channel},"watermark":7}}"#,
    );
    let share_closing = format!(
        r#"{{"kind":"share","revocation":{{"operation_id":"{D1}","family":{family},"watermark":8}}}}"#,
    );
    let share_basis_json = format!(
        concat!(
            r#"{{"kind":"share","grant":{{"family":{0},"share_revision":5,"target_ancestry":"{1}","#,
            r#""capability":"resolve_approval","policy_revision":6,"actor":"{2}"}}}}"#,
        ),
        family, D2, D1,
    );
    let channel_request = request_json();
    let share_request = replace(
        &replace(&channel_request, "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    for (wire, closing, basis, watermark) in [
        (
            channel_request,
            channel_closing.as_str(),
            r#"{"kind":"owner"}"#,
            7,
        ),
        (
            share_request,
            share_closing.as_str(),
            share_basis_json.as_str(),
            8,
        ),
    ] {
        let request = request(wire.clone());
        let expected_request = format!(
            concat!(
                r#"{{"protocol":1,"registration":"{1}","sender":{{"instance":"sender","#,
                r#""incarnation":"{0}","boot":" First:甲 "}},"closing":{3},"channel":{4},"basis":{5},"#,
                r#""source_consumer":"{2}","custody":"{1}","origin":"{0}","credential_config":"{2}","#,
                r#""target":"{1}","effect_id":" Effect:甲 ","request_digest":"{2}"}}"#,
            ),
            D1, D2, D3, closing, channel, basis,
        );
        let encoded_request = serde_json::to_vec(&request).unwrap();
        assert_eq!(encoded_request, expected_request.as_bytes());
        assert_eq!(
            decode_message::<SenderStopRequestV1>(expected_request.as_bytes()),
            Ok(request.clone())
        );

        let receipt = receipt(replace(
            &replace(&receipt_json(), "/request", wire),
            "/durable_watermark",
            json!(watermark),
        ));
        let expected_receipt = format!(
            concat!(
                r#"{{"protocol":1,"request":{0},"durable_watermark":{1},"barrier_sequence":21,"#,
                r#""stop_sequence":22,"submitters_closed":true,"effects":{{"high_water":12,"#,
                r#""digest":"{2}","unresolved_count":2}}}}"#,
            ),
            expected_request, watermark, D2,
        );
        let encoded_receipt = serde_json::to_vec(&receipt).unwrap();
        assert_eq!(encoded_receipt, expected_receipt.as_bytes());
        let decoded = decode_message::<SenderStopReceiptV1>(expected_receipt.as_bytes()).unwrap();
        assert!(decoded.is_exact_replay_of(&receipt));
        assert_eq!(
            decoded.validate_for(
                &request,
                &request.sender,
                generation(21),
                &parse(journal_json())
            ),
            Ok(())
        );
    }
}

#[test]
fn identity_wire_enum_spellings_are_exact() {
    fn check<T>(values: &[(T, &str)])
    where
        T: DeserializeOwned + Serialize + Copy + Eq + std::fmt::Debug,
    {
        for (value, tag) in values {
            assert_eq!(serde_json::to_value(value).unwrap(), json!(tag));
            assert_eq!(parse::<T>(json!(tag)), *value);
            for wrong in [tag.to_uppercase(), format!(" {tag}"), format!("{tag} ")] {
                assert!(serde_json::from_value::<T>(json!(wrong)).is_err());
            }
        }
    }

    check(&[
        (ChannelOwnerKindV1::Person, "person"),
        (ChannelOwnerKindV1::Organization, "organization"),
    ]);
    check(&[
        (ProtectedCapability::ReadDetails, "read_details"),
        (ProtectedCapability::ReadHistory, "read_history"),
        (ProtectedCapability::ReadArtifacts, "read_artifacts"),
        (ProtectedCapability::ReadFiles, "read_files"),
        (ProtectedCapability::Prompt, "prompt"),
        (ProtectedCapability::ResolveApproval, "resolve_approval"),
        (ProtectedCapability::OperateAgent, "operate_agent"),
    ]);
}

#[test]
fn authenticated_sender_requires_exact_instance_incarnation_and_boot() {
    let expected = request(request_json());
    let presented = request(request_json());
    assert_eq!(
        presented.validate_for(&expected, &expected.sender),
        Ok(generation(7))
    );
    for (path, value) in [
        ("/instance", json!("Sender")),
        ("/instance", json!("sendeR")),
        ("/incarnation", json!(format!("{}2", &D1[..63]))),
        ("/boot", json!("First:甲")),
        ("/boot", json!(" First:乙 ")),
        ("/boot", json!(" First:甲!")),
    ] {
        let authenticated = parse(replace(&sender_json(), path, value));
        assert_eq!(
            presented.validate_for(&expected, &authenticated),
            Err(AudienceMismatch),
            "{path}"
        );
    }
}

#[test]
fn request_contract() {
    let base = request_json();
    let channel_share_basis = replace(&base, "/basis", share_basis());
    let share = replace(&channel_share_basis, "/closing", share_close());

    for (wire, expected) in [
        (base.clone(), Ok(generation(7))),
        (channel_share_basis.clone(), Ok(generation(7))),
        (share.clone(), Ok(generation(8))),
        (
            replace(&base, "/closing", share_close()),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&share, "/basis/grant/share_revision", json!(6)),
            Ok(generation(8)),
        ),
        (
            replace(&share, "/basis/grant/share_revision", json!(7)),
            Err(ProtocolError::InvalidIdentity),
        ),
        (
            replace(
                &channel_share_basis,
                "/basis/grant/share_revision",
                json!(7),
            ),
            Err(ProtocolError::InvalidIdentity),
        ),
        (
            replace(&share, "/closing/revocation/family/generation", json!(5)),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(
                &share,
                "/closing/revocation/family/share_id",
                json!("Share:甲"),
            ),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&share, "/closing/revocation/family/origin", json!(D2)),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&base, "/closing/authority/generation", json!(4)),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&base, "/closing/authority/issuer", json!(D2)),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&base, "/closing/authority/record_incarnation", json!(D3)),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&base, "/closing/authority/owner_kind", json!("person")),
            Err(ProtocolError::EvidenceMismatch),
        ),
        (
            replace(&base, "/closing/authority/owner_subject", json!(D1)),
            Err(ProtocolError::EvidenceMismatch),
        ),
    ] {
        assert_eq!(check_own_binding(wire.clone()), expected, "{wire}");
    }

    let bad_binding = replace(&share, "/closing/revocation/family/generation", json!(5));
    let bad_revision = replace(&bad_binding, "/basis/grant/share_revision", json!(7));
    let bad_version = replace(&bad_revision, "/protocol", json!(2));
    assert_eq!(
        check_own_binding(bad_revision),
        Err(ProtocolError::InvalidIdentity)
    );
    assert_eq!(
        check_own_binding(bad_version.clone()),
        Err(ProtocolError::Unsupported)
    );
    let bad = request(bad_version);
    let expected = request(share.clone());
    assert_eq!(
        bad.validate_for(&expected, &bad.sender),
        Err(ProtocolError::EvidenceMismatch)
    );
    for (path, value) in [
        ("/sender/boot", json!("First:甲")),
        ("/sender/incarnation", json!(D3)),
        ("/sender/instance", json!("Sender")),
    ] {
        let changed = request(replace(&base, path, value));
        assert_eq!(
            bad.validate_for(&expected, &changed.sender),
            Err(ProtocolError::AudienceMismatch)
        );
    }

    // Each revision must keep its full width when projected to the closing rule.
    for (share_revision, policy_revision, expected) in [
        (4_294_967_301u64, 4_294_967_302u64, Ok(generation(8))),
        (4_294_967_302, 4_294_967_302, Ok(generation(8))),
        (
            4_294_967_303,
            4_294_967_302,
            Err(ProtocolError::InvalidIdentity),
        ),
        (7, 4_294_967_302, Ok(generation(8))),
        (4_294_967_301, 6, Err(ProtocolError::InvalidIdentity)),
    ] {
        let wire = replace(&share, "/basis/grant/share_revision", json!(share_revision));
        let wire = replace(
            &wire,
            "/basis/grant/policy_revision",
            json!(policy_revision),
        );
        assert_eq!(
            check_own_binding(wire),
            expected,
            "share revision {share_revision}, policy revision {policy_revision}"
        );
    }
}

#[test]
fn receipt_contract() {
    let base = receipt_json();
    let expected = request(request_json());
    let barrier = generation(21);
    let effects: EffectJournalV1 = parse(journal_json());
    let validate =
        |wire| receipt(wire).validate_for(&expected, &expected.sender, barrier, &effects);
    assert_eq!(validate(base.clone()), Ok(()));
    assert_eq!(
        validate(replace(&base, "/stop_sequence", json!(MAX_GENERATION))),
        Ok(())
    );
    for (pointer, value) in [
        ("/durable_watermark", json!(8)),
        ("/barrier_sequence", json!(20)),
        ("/barrier_sequence", json!(22)),
        ("/stop_sequence", json!(20)),
        ("/stop_sequence", json!(21)),
        ("/submitters_closed", json!(false)),
        ("/effects/high_water", json!(13)),
        ("/effects/unresolved_count", json!(3)),
        ("/effects/digest", json!(D1)),
    ] {
        assert_eq!(
            validate(replace(&base, pointer, value)),
            Err(ProtocolError::EvidenceMismatch),
            "{pointer}"
        );
    }

    let bad = replace(&base, "/effects/unresolved_count", json!(13));
    let invalid_effects = receipt(bad.clone());
    assert_eq!(
        invalid_effects.validate_for(
            &expected,
            &expected.sender,
            barrier,
            &invalid_effects.effects
        ),
        Err(ProtocolError::EvidenceMismatch),
    );
    let bad = replace(&bad, "/request/protocol", json!(2));
    let bad_receipt = receipt(bad.clone());
    assert_eq!(validate(bad.clone()), Err(ProtocolError::EvidenceMismatch));
    assert_eq!(
        bad_receipt.validate_for(&bad_receipt.request, &expected.sender, barrier, &effects),
        Err(ProtocolError::Unsupported),
    );
    let foreign_sender = parse(replace(&sender_json(), "/boot", json!("first")));
    assert_eq!(
        bad_receipt.validate_for(&bad_receipt.request, &foreign_sender, barrier, &effects),
        Err(ProtocolError::AudienceMismatch),
    );
    let wrong_version = receipt(replace(&bad, "/protocol", json!(2)));
    assert_eq!(
        wrong_version.validate_for(&bad_receipt.request, &foreign_sender, barrier, &effects),
        Err(ProtocolError::Unsupported),
    );
    let share = replace(
        &replace(&request_json(), "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    let share_wire = replace(
        &replace(&base, "/request", share.clone()),
        "/durable_watermark",
        json!(8),
    );
    let share_request = request(share);
    assert_eq!(
        receipt(share_wire).validate_for(&share_request, &share_request.sender, barrier, &effects),
        Ok(()),
    );

    let large_watermark = 4_294_967_303u64;
    let large_barrier = 4_294_967_317u64;
    let large_request = replace(
        &request_json(),
        "/closing/watermark",
        json!(large_watermark),
    );
    let large = replace(&base, "/request", large_request.clone());
    let large = replace(&large, "/durable_watermark", json!(large_watermark));
    let large = replace(&large, "/barrier_sequence", json!(large_barrier));
    let large = replace(&large, "/stop_sequence", json!(large_barrier + 1));
    let expected = request(large_request);
    let validate = |wire| {
        receipt(wire).validate_for(
            &expected,
            &expected.sender,
            generation(large_barrier),
            &effects,
        )
    };
    assert_eq!(validate(large.clone()), Ok(()));
    for (field, value) in [
        ("/durable_watermark", 7),
        ("/barrier_sequence", 21),
        ("/stop_sequence", 22),
        ("/stop_sequence", large_barrier),
    ] {
        assert_eq!(
            validate(replace(&large, field, json!(value))),
            Err(EvidenceMismatch),
            "{field}={value}",
        );
    }
}

#[test]
fn closing_selection_uses_the_bound_family_or_authority() {
    let channel = replace(&request_json(), "/closing/watermark", json!(37));
    let share_close = replace(&share_close(), "/revocation/watermark", json!(73));
    let owner_share = replace(&channel, "/closing", share_close);
    let share = replace(&owner_share, "/basis", share_basis());
    let channel_for_share = replace(&channel, "/basis", share_basis());
    let mismatched_authority = replace(&channel_for_share, "/channel/generation", json!(5));
    let mismatched_family = replace(&share, "/basis/grant/family/generation", json!(5));
    let moved_family = replace(
        &mismatched_family,
        "/closing/revocation/family/generation",
        json!(5),
    );

    for (wire, outcome) in [
        (channel, Ok(generation(37))),
        (channel_for_share, Ok(generation(37))),
        (mismatched_authority, Err(ProtocolError::EvidenceMismatch)),
        (owner_share, Err(ProtocolError::EvidenceMismatch)),
        (share, Ok(generation(73))),
        (mismatched_family, Err(ProtocolError::EvidenceMismatch)),
        (moved_family, Ok(generation(73))),
    ] {
        assert_eq!(check_own_binding(wire.clone()), outcome, "{wire}");
    }
}

#[test]
fn request_refusal_order_preserves_closing_result() {
    let valid = replace(&request_json(), "/closing/watermark", json!(19));
    let share = replace(&valid, "/basis", share_basis());
    let bad = request(replace(&share, "/basis/grant/share_revision", json!(7)));
    let different = request(replace(&share, "/target", json!(D1)));
    let foreign_sender = parse(replace(&sender_json(), "/boot", json!("Other")));

    for (expected, sender, outcome) in [
        (
            &different,
            &foreign_sender,
            Err(ProtocolError::AudienceMismatch),
        ),
        (&bad, &foreign_sender, Err(ProtocolError::AudienceMismatch)),
        (
            &different,
            &bad.sender,
            Err(ProtocolError::EvidenceMismatch),
        ),
        (&bad, &bad.sender, Err(ProtocolError::InvalidIdentity)),
    ] {
        assert_eq!(bad.validate_for(expected, sender), outcome);
    }
    assert_eq!(check_own_binding(share), Ok(generation(19)));
}

#[test]
fn receipt_refusal_order_preserves_request_result() {
    let valid_request = replace(&request_json(), "/closing/watermark", json!(19));
    let nested = replace(&valid_request, "/basis", share_basis());
    let nested = replace(&nested, "/basis/grant/share_revision", json!(7));
    let wire = replace(&receipt_json(), "/durable_watermark", json!(19));
    let wire = replace(&wire, "/barrier_sequence", json!(32));
    let wire = replace(&wire, "/stop_sequence", json!(33));

    let journal = replace(&journal_json(), "/high_water", json!(55));
    let journal = replace(&journal, "/unresolved_count", json!(55));
    let retained = parse(journal.clone());
    let different_effects = parse(replace(&journal, "/digest", json!(D1)));
    let good = replace(
        &replace(&wire, "/request", valid_request),
        "/effects",
        journal,
    );
    let bad = replace(&good, "/request", nested);
    let bad = replace(&bad, "/effects/unresolved_count", json!(56));
    let bad = replace(&bad, "/stop_sequence", json!(32));

    for (wire, effects, outcome) in [
        (good.clone(), &retained, Ok(())),
        (
            good,
            &different_effects,
            Err(ProtocolError::EvidenceMismatch),
        ),
        (bad.clone(), &retained, Err(ProtocolError::InvalidIdentity)),
        (
            replace(&bad, "/protocol", json!(2)),
            &retained,
            Err(ProtocolError::Unsupported),
        ),
    ] {
        let receipt = receipt(wire);
        assert_eq!(
            receipt.validate_for(
                &receipt.request,
                &receipt.request.sender,
                generation(32),
                effects
            ),
            outcome,
        );
    }
}

#[test]
fn receipt_compares_complete_retained_journal() {
    let observed = receipt(receipt_json());
    let retained = journal_json();
    for (journal, expected) in [
        (retained.clone(), Ok(())),
        (
            replace(&retained, "/high_water", json!(13)),
            Err(EvidenceMismatch),
        ),
        (
            replace(&retained, "/unresolved_count", json!(3)),
            Err(EvidenceMismatch),
        ),
        (
            replace(&retained, "/digest", json!(format!("{}2", &D2[..63]))),
            Err(EvidenceMismatch),
        ),
    ] {
        assert_eq!(
            observed.validate_for(
                &observed.request,
                &observed.request.sender,
                generation(21),
                &parse(journal)
            ),
            expected
        );
    }
}

const REQUEST_EDITS: &[(&str, &str)] = &[
    ("/protocol", "2"),
    ("/registration", "D1"),
    ("/sender/instance", "\"Sender\""),
    ("/sender/incarnation", "D2"),
    ("/sender/boot", "\"First:甲\""),
    ("/closing/operation_id", "D3"),
    ("/closing/authority/issuer", "D2"),
    ("/closing/authority/record_incarnation", "D3"),
    ("/closing/authority/owner_kind", "\"person\""),
    ("/closing/authority/owner_subject", "D1"),
    ("/closing/authority/generation", "4"),
    ("/closing/watermark", "8"),
    ("/channel/issuer", "D2"),
    ("/channel/record_incarnation", "D3"),
    ("/channel/owner_kind", "\"person\""),
    ("/channel/owner_subject", "D1"),
    ("/channel/generation", "4"),
    ("/source_consumer", "D2"),
    ("/custody", "D3"),
    ("/origin", "D2"),
    ("/credential_config", "D2"),
    ("/target", "D1"),
    ("/effect_id", "\"Effect:甲\""),
    ("/request_digest", "D2"),
];

fn replacement(raw: &str) -> Value {
    match raw {
        "D1" => json!(D1),
        "D2" => json!(D2),
        "D3" => json!(D3),
        raw => serde_json::from_str(raw).unwrap(),
    }
}

#[test]
fn replay_compares_invalid_receipts_without_revalidating() {
    let invalid = replace(&receipt_json(), "/protocol", json!(2));
    let invalid = replace(&invalid, "/effects/high_water", json!(0));
    let first = receipt(invalid.clone());
    let identical = receipt(invalid.clone());
    assert_eq!(first, identical);
    assert!(first.is_exact_replay_of(&identical));
    assert_eq!(
        first.validate_for(
            &first.request,
            &first.request.sender,
            first.barrier_sequence,
            &first.effects
        ),
        Err(Unsupported)
    );

    let different = receipt(replace(&invalid, "/effects/unresolved_count", json!(3)));
    assert_ne!(first, different);
    assert!(!first.is_exact_replay_of(&different));
    assert!(!different.is_exact_replay_of(&first));
}

#[test]
fn replay_contract() {
    let base = receipt_json();
    let original = receipt(base.clone());
    let equal = receipt(base.clone());
    assert_eq!(original.clone(), equal);
    assert!(equal.is_exact_replay_of(&original));
    assert!(original.is_exact_replay_of(&equal));

    for (pointer, raw) in REQUEST_EDITS {
        let altered = replace(&base, &format!("/request{pointer}"), replacement(raw));
        let altered = receipt(altered);
        assert_ne!(altered.request, original.request, "{pointer}");
        assert_eq!(
            altered
                .request
                .validate_for(&original.request, &altered.request.sender),
            Err(ProtocolError::EvidenceMismatch),
            "{pointer}",
        );
        assert!(!altered.is_exact_replay_of(&original), "{pointer}");
        assert!(!original.is_exact_replay_of(&altered), "{pointer}");
    }
    for (pointer, value) in [("/basis", share_basis()), ("/closing", share_close())] {
        let expected = request(replace(&request_json(), pointer, value));
        assert_eq!(
            original
                .request
                .validate_for(&expected, &original.request.sender),
            Err(ProtocolError::EvidenceMismatch),
            "{pointer}",
        );
    }
    for (pointer, value) in [
        ("/protocol", json!(2)),
        ("/durable_watermark", json!(8)),
        ("/durable_watermark", json!(4_294_967_303u64)),
        ("/barrier_sequence", json!(19)),
        ("/barrier_sequence", json!(4_294_967_317u64)),
        ("/stop_sequence", json!(23)),
        ("/stop_sequence", json!(4_294_967_318u64)),
        ("/submitters_closed", json!(false)),
        ("/effects/high_water", json!(13)),
        ("/effects/unresolved_count", json!(3)),
        ("/effects/digest", json!(D1)),
        ("/effects/digest", json!(format!("{}2", &D2[..63]))),
        ("/request/basis", share_basis()),
        ("/request/closing", share_close()),
    ] {
        let changed = receipt(replace(&base, pointer, value));
        assert!(!original.is_exact_replay_of(&changed), "{pointer}");
        assert!(!changed.is_exact_replay_of(&original), "{pointer}");
    }
    let wire = replace(
        &replace(&base, "/request/basis", share_basis()),
        "/request/closing",
        share_close(),
    );
    let shared = receipt(wire.clone());
    for (pointer, raw) in [
        ("/request/basis/grant/family/origin", "D1"),
        ("/request/basis/grant/family/share_id", "\"Share:甲\""),
        ("/request/basis/grant/family/generation", "5"),
        ("/request/basis/grant/share_revision", "4"),
        ("/request/basis/grant/policy_revision", "5"),
        ("/request/basis/grant/target_ancestry", "D3"),
        ("/request/basis/grant/actor", "D3"),
        ("/request/basis/grant/capability", "\"prompt\""),
        ("/request/closing/revocation/operation_id", "D2"),
        ("/request/closing/revocation/family/origin", "D2"),
        (
            "/request/closing/revocation/family/share_id",
            "\"Share:甲\"",
        ),
        ("/request/closing/revocation/family/generation", "5"),
        ("/request/closing/revocation/watermark", "7"),
    ] {
        let changed = receipt(replace(&wire, pointer, replacement(raw)));
        assert_eq!(
            shared
                .request
                .validate_for(&changed.request, &shared.request.sender),
            Err(ProtocolError::EvidenceMismatch),
            "{pointer}",
        );
        assert!(!shared.is_exact_replay_of(&changed), "{pointer}");
        assert!(!changed.is_exact_replay_of(&shared), "{pointer}");
    }
}

#[test]
fn opaque_id_validates_combined_boundaries() {
    use serde::de::value::{Error as ValueError, StrDeserializer};

    for (raw, bytes, accepted) in [
        (format!(" {}é ", "x".repeat(124)), 128, true),
        (format!(" {}é ", "x".repeat(125)), 129, false),
        ("🦀".repeat(32), 128, true),
        ("🦀".repeat(32) + "x", 129, false),
        (format!("{}\u{0085}", "x".repeat(126)), 128, false),
        ("\u{2003}".repeat(42) + "  ", 128, false),
        ("\u{2003}".repeat(42) + " x", 128, true),
        ("\u{00a0}\u{2028}".into(), 5, false),
        ("\u{00a0}X\u{2028}".into(), 6, true),
        ("\u{200b}".into(), 3, true),
        ("\u{feff}".into(), 3, true),
        ("x\u{001f}".into(), 2, false),
        ("x\u{007f}".into(), 2, false),
        ("x\u{009f}".into(), 3, false),
        ("A\u{0085}Z".into(), 4, false),
        ("x~".into(), 2, true),
        ("x\u{00a0}".into(), 3, true),
    ] {
        assert_eq!(raw.len(), bytes);
        let decoded = OpaqueId::deserialize(StrDeserializer::<ValueError>::new(&raw));
        let constructed = OpaqueId::new(&raw);
        if accepted {
            assert_eq!(constructed.unwrap().as_str(), raw);
            assert_eq!(decoded.unwrap().as_str(), raw);
        } else {
            assert_eq!(constructed, Err(ProtocolError::InvalidIdentity));
            assert_eq!(
                decoded.unwrap_err().to_string(),
                "invalid resource execution identity"
            );
        }
    }
}

#[test]
fn generation_deserialization_preserves_outcomes() {
    use serde::de::Visitor;
    use std::cell::Cell;

    thread_local! {
        static CUSTOM_CALLS: Cell<u32> = const { Cell::new(0) };
    }

    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    enum DecodeError {
        #[error("expected deserialize_u64")]
        WrongDispatch,
        #[error("malformed unsigned input")]
        Malformed,
        #[error("{0}")]
        Custom(String),
    }

    impl serde::de::Error for DecodeError {
        fn custom<T: std::fmt::Display>(message: T) -> Self {
            CUSTOM_CALLS.set(CUSTOM_CALLS.get() + 1);
            Self::Custom(message.to_string())
        }
    }

    struct UnsignedOnly(Result<u64, DecodeError>);

    impl<'de> serde::Deserializer<'de> for UnsignedOnly {
        type Error = DecodeError;

        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
            Err(DecodeError::WrongDispatch)
        }

        fn deserialize_u64<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
            visitor.visit_u64(self.0?)
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }

    assert_eq!(
        Generation::deserialize(UnsignedOnly(Err(DecodeError::Malformed))),
        Err(DecodeError::Malformed),
    );
    assert_eq!(CUSTOM_CALLS.replace(0), 0);
    for value in [1, 4_294_967_299, MAX_GENERATION] {
        assert_eq!(
            Generation::deserialize(UnsignedOnly(Ok(value))).map(Generation::get),
            Ok(value),
        );
        assert_eq!(CUSTOM_CALLS.replace(0), 0);
    }
    for value in [0, MAX_GENERATION + 1, u64::MAX] {
        assert_eq!(
            Generation::deserialize(UnsignedOnly(Ok(value))),
            Err(DecodeError::Custom(
                "invalid resource execution identity".into()
            )),
        );
        assert_eq!(CUSTOM_CALLS.replace(0), 1);
    }
}

#[test]
fn generation_serializes_via_the_unsigned_primitive() {
    use std::io::{self, Write};

    struct UnsignedFormatter;

    impl serde_json::ser::Formatter for UnsignedFormatter {
        fn write_u64<W: ?Sized + Write>(&mut self, writer: &mut W, value: u64) -> io::Result<()> {
            write!(writer, "u64={value}")
        }
    }

    for (value, expected) in [
        (1, b"u64=1".as_slice()),
        (9_223_372_036_854_775_807, b"u64=9223372036854775807"),
    ] {
        let mut bytes = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, UnsignedFormatter);
        generation(value).serialize(&mut serializer).unwrap();
        assert_eq!(bytes, expected);
    }
}

#[test]
fn original_key_contract() {
    let channel = request_json();
    let person = replace(
        &replace(&channel, "/channel/owner_kind", json!("person")),
        "/closing/authority/owner_kind",
        json!("person"),
    );
    let share = replace(
        &replace(&channel, "/basis", share_basis()),
        "/closing",
        share_close(),
    );
    for (wire, expected, watermark) in [
        (
            channel,
            "b3904ad54e62f31455483c892e94f2d3a7f2ce979789af5b08bcf354330e1447",
            7,
        ),
        (
            person,
            "563b3c817b08fe8463dc046617cc37d153345e260f69332ed442270931ac1614",
            7,
        ),
        (
            share,
            "0944c4b0b4aac8c38d8dd7ea1856fc4cc6495ce4bac36a7387d72d5b4af45b06",
            8,
        ),
    ] {
        let original = request(wire.clone());
        let original_key = original.original_key().unwrap();
        assert_eq!(original_key.as_str(), expected);
        assert_eq!(legacy_original_key(&original), Ok(original_key.clone()));
        assert_eq!(
            original.validate_for(&original, &original.sender),
            Ok(generation(watermark))
        );
        for (path, value) in [
            ("/sender/boot", json!("Next")),
            ("/source_consumer", json!(D2)),
            ("/custody", json!(D3)),
            ("/origin", json!(D2)),
            ("/credential_config", json!(D2)),
            ("/target", json!(D3)),
            ("/effect_id", json!("Other effect")),
            ("/request_digest", json!(D2)),
        ] {
            let changed = request(replace(&wire, path, value));
            assert_eq!(changed.original_key(), original.original_key(), "{path}");
            assert_eq!(
                changed.validate_for(&original, &changed.sender),
                Err(ProtocolError::EvidenceMismatch)
            );
        }
        for registration in [
            D3,
            "234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef2",
        ] {
            let wrong_registration = request(replace(&wire, "/registration", json!(registration)));
            assert_eq!(wrong_registration.registration.as_str(), registration);
            assert_ne!(wrong_registration.original_key().unwrap(), original_key);
        }
        assert_eq!(
            request(replace(&wire, "/protocol", json!(0))).original_key(),
            Err(ProtocolError::Unsupported)
        );
    }
    let bad_close = replace(&request_json(), "/closing/authority/generation", json!(4));
    assert_eq!(
        request(bad_close).original_key(),
        Err(ProtocolError::EvidenceMismatch)
    );
    let bad_revision = replace(
        &replace(&request_json(), "/basis", share_basis()),
        "/basis/grant/share_revision",
        json!(7),
    );
    assert_eq!(
        request(bad_revision).original_key(),
        Err(ProtocolError::InvalidIdentity)
    );
}

#[test]
fn share_key_frames_a_maximum_length_utf8_identifier() {
    const ORIGIN: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
    let share_id = format!("A{}Z", "甲".repeat(42));
    assert_eq!(share_id.len(), 128);
    let family_generation = 1_234_567_890_123_456_789u64;
    let family = json!({
        "origin": ORIGIN,
        "share_id": share_id,
        "generation": family_generation,
    });
    let basis = replace(&share_basis(), "/grant/family", family.clone());
    let closing = replace(
        &replace(&share_close(), "/revocation/family", family),
        "/revocation/watermark",
        json!(9_223_372_036_854_775_807u64),
    );
    let request = request(replace(
        &replace(&request_json(), "/basis", basis),
        "/closing",
        closing,
    ));
    let encoded = serde_json::to_vec(&request.closing).unwrap();
    let expected = format!(
        concat!(
            r#"{{"kind":"share","revocation":{{"operation_id":"{}","family":{{"#,
            r#""origin":"{}","share_id":"{}","generation":{}}},"watermark":9223372036854775807}}}}"#,
        ),
        D1, ORIGIN, share_id, family_generation,
    );
    assert_eq!(encoded, expected.as_bytes());
    assert_eq!(
        decode_message::<SenderClosingV1>(&encoded),
        Ok(request.closing.clone())
    );
    let key = request.original_key().unwrap();
    assert_eq!(
        key.as_str(),
        "e52043e9aeea2ae5bfed4b74dfb7eea841316a6c6c42849b027e54d8d708efe7"
    );
    assert_eq!(legacy_original_key(&request), Ok(key));
}

fn assert_identity_diagnostic_writes() {
    use serde::de::{value::U64Deserializer, Expected, Unexpected};
    use std::fmt;

    struct Writer<'a> {
        expected: &'a str,
        result: fmt::Result,
        writes: usize,
    }

    impl fmt::Write for Writer<'_> {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            assert_eq!(text, self.expected);
            self.writes += 1;
            self.result
        }
    }

    fn assert_one_write(args: fmt::Arguments<'_>, expected: &str) {
        for result in [Ok(()), Err(fmt::Error)] {
            let mut writer = Writer {
                expected,
                result,
                writes: 0,
            };
            assert_eq!(fmt::write(&mut writer, args), result);
            assert_eq!(writer.writes, 1);
        }
    }

    #[derive(Debug, thiserror::Error)]
    #[error("{0}")]
    struct ObservedExpectation(String);

    impl serde::de::Error for ObservedExpectation {
        fn custom<T: fmt::Display>(message: T) -> Self {
            Self(format!("unexpected custom error: {message}"))
        }

        fn invalid_type(_: Unexpected<'_>, expected: &dyn Expected) -> Self {
            let text = expected.to_string();
            assert_one_write(format_args!("{expected:*>#40.2}"), &text);
            Self(text)
        }
    }

    let opaque = OpaqueId::new(" Id:甲 ").unwrap();
    let digest = Digest::new(D2).unwrap();
    assert_one_write(format_args!("{opaque:*>#40.2?}"), "OpaqueId([redacted])");
    assert_one_write(format_args!("{digest:*>#40.2?}"), "Digest([redacted])");
    assert_eq!(
        OpaqueId::deserialize(U64Deserializer::<ObservedExpectation>::new(5))
            .unwrap_err()
            .0,
        "a bounded opaque identifier"
    );
    assert_eq!(
        Digest::deserialize(U64Deserializer::<ObservedExpectation>::new(5))
            .unwrap_err()
            .0,
        "a lowercase SHA-256 digest"
    );
}

#[test]
fn identity_values_use_string_wire_dispatch() {
    use serde::de::Visitor;
    use std::cell::Cell;

    thread_local! {
        static CUSTOM_CALLS: Cell<u32> = const { Cell::new(0) };
    }

    #[derive(Debug, PartialEq, Eq, thiserror::Error)]
    enum DecodeError {
        #[error("expected deserialize_str")]
        WrongDispatch,
        #[error("malformed string input")]
        Malformed,
        #[error("{0}")]
        Custom(String),
        #[error("visitor error: {0}")]
        AtInput(Box<DecodeError>),
    }

    impl serde::de::Error for DecodeError {
        fn custom<T: std::fmt::Display>(message: T) -> Self {
            CUSTOM_CALLS.set(CUSTOM_CALLS.get() + 1);
            Self::Custom(message.to_string())
        }
    }

    enum Text<'a> {
        Borrowed(&'a str),
        Transient(&'a str),
        Owned(String),
    }

    struct StringOnly<'a>(Result<Text<'a>, DecodeError>);

    impl<'de> serde::Deserializer<'de> for StringOnly<'de> {
        type Error = DecodeError;

        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Self::Error> {
            Err(DecodeError::WrongDispatch)
        }

        fn deserialize_str<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, Self::Error> {
            let decoded = match self.0? {
                Text::Borrowed(raw) => visitor.visit_borrowed_str(raw),
                Text::Transient(raw) => visitor.visit_str(raw),
                Text::Owned(raw) => visitor.visit_string(raw),
            };
            decoded.map_err(|error| DecodeError::AtInput(Box::new(error)))
        }

        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct enum identifier ignored_any
        }
    }

    let opaque_text = " Id:甲 ";
    for input in [
        Text::Borrowed(opaque_text),
        Text::Transient(opaque_text),
        Text::Owned(opaque_text.into()),
    ] {
        let opaque = OpaqueId::deserialize(StringOnly(Ok(input))).unwrap();
        assert_eq!(CUSTOM_CALLS.replace(0), 0, "accepted opaque ID");
        assert_eq!(opaque.as_str(), opaque_text);
        assert_eq!(serde_json::to_string(&opaque).unwrap(), "\" Id:甲 \"");
    }
    for input in [
        Text::Borrowed(D2),
        Text::Transient(D2),
        Text::Owned(D2.into()),
    ] {
        let digest = Digest::deserialize(StringOnly(Ok(input))).unwrap();
        assert_eq!(CUSTOM_CALLS.replace(0), 0, "accepted digest");
        assert_eq!(digest.as_str(), D2);
        assert_eq!(serde_json::to_string(&digest).unwrap(), format!("\"{D2}\""));
    }

    let refusal = || {
        Err(DecodeError::AtInput(Box::new(DecodeError::Custom(
            "invalid resource execution identity".into(),
        ))))
    };
    for invalid in [
        Text::Borrowed(""),
        Text::Transient("\0A"),
        Text::Owned("\u{2003}".into()),
    ] {
        assert_eq!(
            OpaqueId::deserialize(StringOnly(Ok(invalid))).map(|_| ()),
            refusal(),
        );
        assert_eq!(CUSTOM_CALLS.replace(0), 1, "refused opaque ID");
    }
    for invalid in [
        Text::Borrowed(""),
        Text::Transient("0"),
        Text::Owned("F".repeat(64)),
    ] {
        assert_eq!(
            Digest::deserialize(StringOnly(Ok(invalid))).map(|_| ()),
            refusal(),
        );
        assert_eq!(CUSTOM_CALLS.replace(0), 1, "refused digest");
    }
    assert_eq!(
        OpaqueId::deserialize(StringOnly(Err(DecodeError::Malformed))),
        Err(DecodeError::Malformed),
    );
    assert_eq!(CUSTOM_CALLS.replace(0), 0, "malformed opaque ID input");
    assert_eq!(
        Digest::deserialize(StringOnly(Err(DecodeError::Malformed))),
        Err(DecodeError::Malformed),
    );
    assert_eq!(CUSTOM_CALLS.replace(0), 0, "malformed digest input");
}

#[test]
fn identity_diagnostics_use_fixed_text() {
    use serde::de::value::{Error as ValueError, U64Deserializer};

    assert_eq!(
        format!("{:?}", OpaqueId::new(" Id:甲 ").unwrap()),
        "OpaqueId([redacted])"
    );
    assert_eq!(
        format!("{:?}", Digest::new(D2).unwrap()),
        "Digest([redacted])"
    );
    assert_eq!(
        OpaqueId::deserialize(U64Deserializer::<ValueError>::new(5))
            .unwrap_err()
            .to_string(),
        "invalid type: integer `5`, expected a bounded opaque identifier"
    );
    assert_identity_diagnostic_writes();
    assert_eq!(
        Digest::deserialize(U64Deserializer::<ValueError>::new(5))
            .unwrap_err()
            .to_string(),
        "invalid type: integer `5`, expected a lowercase SHA-256 digest"
    );
}

#[test]
fn identity_deserialization_preserves_outcomes() {
    generation_deserialization_preserves_outcomes();
    identity_values_use_string_wire_dispatch();
    identity_diagnostics_use_fixed_text();
}

#[test]
fn protocol_error_traits_preserve_all_variants() {
    use std::error::Error;

    fn copy_value<T: Copy + Eq>(value: T) -> T {
        value
    }

    fn clone_value<T: Clone>(value: &T) -> T {
        value.clone()
    }

    let cases = [
        (
            ProtocolError::Unsupported,
            "Unsupported",
            "resource execution protocol is unsupported",
        ),
        (
            ProtocolError::InvalidIdentity,
            "InvalidIdentity",
            "invalid resource execution identity",
        ),
        (
            ProtocolError::AudienceMismatch,
            "AudienceMismatch",
            "resource execution audience does not match",
        ),
        (
            ProtocolError::EvidenceMismatch,
            "EvidenceMismatch",
            "resource execution evidence does not match",
        ),
        (
            ProtocolError::Expired,
            "Expired",
            "resource execution lease expired",
        ),
        (
            ProtocolError::Capacity,
            "Capacity",
            "resource execution capacity reached",
        ),
        (
            ProtocolError::Unknown,
            "Unknown",
            "resource execution outcome is unknown",
        ),
        (
            ProtocolError::Unavailable,
            "Unavailable",
            "resource execution transport is unavailable",
        ),
    ];

    for (index, (error, debug, display)) in cases.iter().enumerate() {
        assert_eq!(format!("{:?}", copy_value(*error)), *debug);
        assert_eq!(format!("{:?}", clone_value(error)), *debug);
        assert_eq!(format!("{error:?}"), *debug);
        assert_eq!(error.to_string(), *display);
        assert!(Error::source(error).is_none());
        for (other_index, (other, ..)) in cases.iter().enumerate() {
            assert_eq!(error == other, index == other_index);
        }
    }
}

#[test]
fn grant_family_key_traits_preserve_all_fields() {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    fn hash(value: &impl Hash) -> u64 {
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        hasher.finish()
    }

    let inputs = [
        (D1, " Share:A ", 1),
        (D1, " Share:A ", 1),
        (D2, " Share:A ", 1),
        (D1, " Share:B ", 1),
        (D1, " Share:A ", 4_294_967_297),
        (D2, " A ", 1),
        (D1, " Share:A ", 2),
        (D1, "Share:A", 1),
        (D1, "share:a", 1),
    ];
    let keys = inputs.map(|(origin, share_id, value)| GrantFamilyKey {
        origin: Digest::new(origin).unwrap(),
        share_id: OpaqueId::new(share_id).unwrap(),
        generation: generation(value),
    });

    for (key, expected) in keys.iter().zip(inputs) {
        let cloned = Clone::clone(key);
        assert_eq!(
            (
                cloned.origin.as_str(),
                cloned.share_id.as_str(),
                cloned.generation.get(),
            ),
            expected
        );
        assert_eq!(&cloned, key);
        assert_eq!(hash(key), hash(&expected));
        for (other, other_expected) in keys.iter().zip(inputs) {
            assert_eq!(key == other, expected == other_expected);
            assert_eq!(key.cmp(other), expected.cmp(&other_expected));
            assert_eq!(
                key.partial_cmp(other),
                expected.partial_cmp(&other_expected)
            );
        }
    }
}

#[test]
fn composite_debug_redacts_nested_identities() {
    fn check<T: DeserializeOwned + std::fmt::Debug>(wire: Value, expected: &str) {
        assert_eq!(format!("{:?}", parse::<T>(wire)), expected);
    }

    let family = "GrantFamilyKey { origin: Digest([redacted]), share_id: OpaqueId([redacted]), \
                  generation: Generation(4) }";
    let grant = format!(
        "GrantKey {{ family: {family}, share_revision: Generation(5), \
         target_ancestry: Digest([redacted]), capability: ResolveApproval, \
         policy_revision: Generation(6), actor: Digest([redacted]) }}"
    );
    let revocation = format!(
        "RevocationKeyV1 {{ operation_id: Digest([redacted]), family: {family}, \
         watermark: Generation(8) }}"
    );
    let sender = "SenderIdentityV1 { instance: OpaqueId([redacted]), \
                  incarnation: Digest([redacted]), boot: OpaqueId([redacted]) }";
    let authority = "ChannelAuthorityV1 { issuer: Digest([redacted]), \
                     record_incarnation: Digest([redacted]), owner_kind: Organization, \
                     owner_subject: Digest([redacted]), generation: Generation(3) }";
    let journal =
        "EffectJournalV1 { high_water: 12, digest: Digest([redacted]), unresolved_count: 2 }";
    let owner = "Owner";
    let share = format!("Share {{ grant: {grant} }}");
    let channel_closing = format!(
        "Channel {{ operation_id: Digest([redacted]), authority: {authority}, \
         watermark: Generation(7) }}"
    );
    let share_closing = format!("Share {{ revocation: {revocation} }}");

    check::<GrantFamilyKey>(family_json(), family);
    check::<GrantKey>(grant_json(), &grant);
    check::<RevocationKeyV1>(revocation_json(), &revocation);
    check::<SenderIdentityV1>(sender_json(), sender);
    check::<ChannelAuthorityV1>(channel_json(), authority);
    check::<EffectJournalV1>(journal_json(), journal);
    check::<SenderBasisV1>(json!({"kind": "owner"}), owner);
    check::<SenderBasisV1>(share_basis(), &share);
    check::<SenderClosingV1>(channel_close(), &channel_closing);
    check::<SenderClosingV1>(share_close(), &share_closing);

    for (basis, basis_debug, closing, closing_debug) in [
        (
            json!({"kind": "owner"}),
            owner,
            channel_close(),
            channel_closing.as_str(),
        ),
        (
            share_basis(),
            share.as_str(),
            share_close(),
            share_closing.as_str(),
        ),
    ] {
        let mut request_wire = request_json();
        request_wire["basis"] = basis;
        request_wire["closing"] = closing;
        let request = format!(
            "SenderStopRequestV1 {{ protocol: 1, registration: Digest([redacted]), \
             sender: {sender}, closing: {closing_debug}, channel: {authority}, \
             basis: {basis_debug}, source_consumer: Digest([redacted]), \
             custody: Digest([redacted]), origin: Digest([redacted]), credential_config: Digest([redacted]), \
             target: Digest([redacted]), effect_id: OpaqueId([redacted]), \
             request_digest: Digest([redacted]) }}"
        );
        check::<SenderStopRequestV1>(request_wire.clone(), &request);
        let mut receipt_wire = receipt_json();
        receipt_wire["request"] = request_wire;
        let receipt = format!(
            "SenderStopReceiptV1 {{ protocol: 1, request: {request}, \
             durable_watermark: Generation(7), barrier_sequence: Generation(21), \
             stop_sequence: Generation(22), submitters_closed: true, effects: {journal} }}"
        );
        check::<SenderStopReceiptV1>(receipt_wire, &receipt);
    }
}

#[test]
fn identity_wrappers_keep_string_size_and_alignment() {
    use std::mem::{align_of, size_of};

    fn layout<T>() -> (usize, usize) {
        (size_of::<T>(), align_of::<T>())
    }

    let expected = layout::<String>();
    assert_eq!(
        (layout::<OpaqueId>(), layout::<Digest>()),
        (expected, expected)
    );
}
