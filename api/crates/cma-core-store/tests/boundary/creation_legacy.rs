use cma_core_store::creation_evidence::RetainedReceipt;
use cma_core_store::creation_legacy::rules::{
    claim_answer, created_sandbox_exact, current_row, fingerprint_matches, hex_digit, legacy_id,
    legacy_source, lifecycle_identity, receipt_created, ClaimAnswer, ClaimFacts, IdentityAnswer,
    LegacyGap, LegacyOperation, LegacySource, StoredClaim, WireAlgorithm,
};
use cma_core_store::creation_legacy::{generic_bytes, receipt, stored_claim};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, Document};

const ID: &str = "0123456789abcdef0123456789abcdef";
const OTHER: &str = "ffffffffffffffffffffffffffffffff";

fn digest(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fingerprint() -> Vec<u8> {
    (0..32_u8)
        .map(|index| index.wrapping_mul(37) ^ 0xa5)
        .collect()
}

#[test]
fn old_claims_answer_only_while_their_custody_is_on() {
    assert_eq!(
        legacy_source(LegacyOperation::Sandbox, true),
        LegacySource::Claim
    );
    assert_eq!(
        legacy_source(LegacyOperation::Sandbox, false),
        LegacySource::NotCovered
    );
    for custody in [false, true] {
        assert_eq!(
            legacy_source(LegacyOperation::AgentBootstrap, custody),
            LegacySource::Lifecycle
        );
    }
}

#[test]
fn only_the_current_row_version_counts() {
    assert!(current_row(Some(1), 1));
    assert!(!current_row(Some(0), 1) && !current_row(Some(2), 1) && !current_row(None, 1));
}

#[test]
fn a_stored_id_has_exactly_32_lowercase_digits() {
    assert!(legacy_id(ID) && legacy_id(OTHER));
    for invalid in [
        "",
        &ID[1..],
        &format!("{ID}0"),
        &ID.to_uppercase(),
        &format!("{}g", &ID[1..]),
        &format!("{}\u{e9}", &ID[2..]),
    ] {
        assert!(!legacy_id(invalid), "{invalid:?}");
    }
}

#[test]
fn a_fingerprint_matches_only_its_own_digest() {
    for value in 0..16_u8 {
        assert_eq!(
            char::from(hex_digit(value)).to_string(),
            format!("{value:x}")
        );
    }
    for byte in 0..=u8::MAX {
        let mut stored = fingerprint();
        stored[usize::from(byte) % 32] = byte;
        let exact = digest(&stored);
        assert!(fingerprint_matches(&stored, &exact));
        assert!(
            !fingerprint_matches(&stored, &exact.to_uppercase())
                || !exact.contains(char::is_alphabetic)
        );
        for index in 0..32 {
            let mut changed = stored.clone();
            changed[index] ^= 1 << (byte % 8);
            assert!(!fingerprint_matches(&changed, &exact));
        }
        assert!(!fingerprint_matches(&stored[1..], &exact[2..]));
        assert!(!fingerprint_matches(&stored, &exact[1..]));
        assert!(!fingerprint_matches(&stored, &format!("{exact}0")));
    }
}

/// The checks of the old code, in their old order.
fn original<'a>(
    algorithm: WireAlgorithm,
    asked: Option<&str>,
    expected: &str,
    row: &ClaimFacts<'a>,
) -> ClaimAnswer<'a> {
    if algorithm != WireAlgorithm::Sha256 {
        return ClaimAnswer::Gap(LegacyGap::FingerprintUnavailable);
    }
    if asked.is_none() {
        return ClaimAnswer::Gap(LegacyGap::GenerationAmbiguous);
    }
    let claim = match row.claim {
        StoredClaim::Absent => return ClaimAnswer::Gap(LegacyGap::GenerationAmbiguous),
        StoredClaim::Text(id)
            if id.len() == 32
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)) =>
        {
            if asked != Some(id) {
                return ClaimAnswer::Conflict;
            }
            id
        }
        _ => return ClaimAnswer::Unreadable,
    };
    let Some(fingerprint) = row.fingerprint else {
        return ClaimAnswer::Unreadable;
    };
    if fingerprint.len() != 32 {
        return ClaimAnswer::Unreadable;
    }
    if digest(fingerprint) != expected {
        return ClaimAnswer::Conflict;
    }
    let Some(oversize) = row.oversize else {
        return ClaimAnswer::Unreadable;
    };
    if oversize {
        return ClaimAnswer::Gap(LegacyGap::RecoveryRequired);
    }
    match row.receipt {
        RetainedReceipt::Generic(bytes) if bytes.len() <= 65_536 => {
            return ClaimAnswer::Receipt(claim, bytes)
        }
        RetainedReceipt::Absent => {}
        _ => return ClaimAnswer::Unreadable,
    }
    match row.live {
        None => ClaimAnswer::Unreadable,
        Some(true) => ClaimAnswer::InProgress,
        Some(false) => ClaimAnswer::Gap(LegacyGap::RecoveryRequired),
    }
}

#[test]
fn the_claim_answers_equal_the_original_order() {
    let exact = fingerprint();
    let wanted = digest(&exact);
    let changed = [&exact[..31], &[0xff]].concat();
    let (fits, exceeds) = (vec![7; 65_536], vec![7; 65_537]);
    let short = &ID[1..];
    let mut answers = 0;
    for algorithm in [WireAlgorithm::Sha256, WireAlgorithm::Nyxid] {
        for asked in [None, Some(ID), Some(OTHER), Some(short)] {
            for claim in [
                StoredClaim::Absent,
                StoredClaim::Text(ID),
                StoredClaim::Text(short),
                StoredClaim::Other,
            ] {
                for stored in [
                    None,
                    Some(&exact[..]),
                    Some(&changed[..]),
                    Some(&exact[1..]),
                ] {
                    for oversize in [None, Some(false), Some(true)] {
                        for live in [None, Some(false), Some(true)] {
                            for kind in 0..4 {
                                let row = || ClaimFacts {
                                    claim,
                                    fingerprint: stored,
                                    oversize,
                                    receipt: match kind {
                                        0 => RetainedReceipt::Absent,
                                        1 => RetainedReceipt::Generic(&fits),
                                        2 => RetainedReceipt::Generic(&exceeds),
                                        _ => RetainedReceipt::Invalid,
                                    },
                                    live,
                                };
                                let answer = claim_answer(algorithm, asked, &wanted, row());
                                assert!(answer == original(algorithm, asked, &wanted, &row()));
                                answers += usize::from(matches!(answer, ClaimAnswer::Receipt(..)));
                            }
                        }
                    }
                }
            }
        }
    }
    assert_eq!(answers, 3);
}

#[test]
fn a_response_proves_only_its_own_created_sandbox() {
    assert!(receipt_created(201));
    for status in [0, 200, 202, 409, 500] {
        assert!(!receipt_created(status));
    }
    assert!(created_sandbox_exact("sbx_a", "owner", "owner"));
    assert!(!created_sandbox_exact("sbx_a", "other", "owner"));
    assert!(!created_sandbox_exact("sbx_", "owner", "owner"));
}

#[test]
fn an_operation_answers_only_for_its_own_id() {
    assert_eq!(lifecycle_identity(ID, None), IdentityAnswer::Exact);
    assert_eq!(lifecycle_identity(ID, Some(ID)), IdentityAnswer::Exact);
    assert_eq!(
        lifecycle_identity(ID, Some(OTHER)),
        IdentityAnswer::Conflict
    );
    for asked in [None, Some(ID), Some(&ID[1..])] {
        assert_eq!(
            lifecycle_identity(&ID[1..], asked),
            IdentityAnswer::Unreadable
        );
    }
}

#[test]
fn stored_values_are_read_only_in_their_own_type() {
    let binary = |subtype, bytes: &[u8]| {
        Bson::Binary(Binary {
            subtype,
            bytes: bytes.to_vec(),
        })
    };
    let row = |field: &str, value: &Bson| doc! {field: value.clone()};
    assert_eq!(generic_bytes(None), None);
    for bytes in [&b""[..], b"stored"] {
        let value = binary(BinarySubtype::Generic, bytes);
        assert_eq!(generic_bytes(Some(&value)), Some(bytes));
        assert!(
            matches!(receipt(&row("outcome", &value)), RetainedReceipt::Generic(found) if found == bytes)
        );
        assert_eq!(stored_claim(&row("claim_id", &value)), StoredClaim::Other);
    }
    for subtype in [
        BinarySubtype::Function,
        BinarySubtype::BinaryOld,
        BinarySubtype::UuidOld,
        BinarySubtype::Uuid,
        BinarySubtype::Md5,
        BinarySubtype::Encrypted,
        BinarySubtype::Column,
        BinarySubtype::Sensitive,
        BinarySubtype::UserDefined(0x80),
    ] {
        let value = binary(subtype, b"stored");
        assert_eq!(generic_bytes(Some(&value)), None);
        assert!(matches!(
            receipt(&row("outcome", &value)),
            RetainedReceipt::Invalid
        ));
    }
    for value in [
        Bson::Int64(1),
        Bson::Boolean(false),
        Bson::Array(vec![Bson::Int32(1)]),
        Bson::Document(doc! {"claim_id": "stored"}),
    ] {
        assert_eq!(generic_bytes(Some(&value)), None);
        assert!(matches!(
            receipt(&row("outcome", &value)),
            RetainedReceipt::Invalid
        ));
        assert_eq!(stored_claim(&row("claim_id", &value)), StoredClaim::Other);
    }
    let text = Bson::String("stored".into());
    assert_eq!(generic_bytes(Some(&text)), None);
    assert!(matches!(
        receipt(&row("outcome", &text)),
        RetainedReceipt::Invalid
    ));
    assert_eq!(
        stored_claim(&row("claim_id", &text)),
        StoredClaim::Text("stored")
    );
    for missing in [
        Document::new(),
        doc! {"outcome": Bson::Null, "claim_id": Bson::Null},
    ] {
        assert!(matches!(receipt(&missing), RetainedReceipt::Absent));
        assert_eq!(stored_claim(&missing), StoredClaim::Absent);
    }
    assert_eq!(generic_bytes(Some(&Bson::Null)), None);
}
