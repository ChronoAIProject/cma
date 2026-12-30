use cma_runtime_wire::runtime_ledger_maintenance::{
    LedgerBindingArtifactV1, LedgerBindingRefusal, LedgerBindingV1,
};
use cma_runtime_wire::{agent_sandbox::model, runtime_bootstrap, runtime_status};
use serde_json::json;

const LOWER_ALPHANUMERIC: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
const HOME_ALPHABET: &[u8] = b"-_0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

#[test]
fn home_identity_keeps_exact_bytes_and_reexport() {
    fn same_item<T>(_: T, _: T) {}

    same_item(
        cma_runtime_wire::valid_home_identity,
        runtime_status::valid_home_identity,
    );

    let validators: [fn(&str) -> bool; 2] = [
        cma_runtime_wire::valid_home_identity,
        runtime_status::valid_home_identity,
    ];
    for validate in validators {
        for length in 0..=65 {
            let value = "A".repeat(length);
            assert_eq!(validate(&value), length == 43, "length {length}");
        }
        assert!(validate(&"_".repeat(43)));
        assert!(validate(&"-".repeat(43)));

        let mut candidate = [b'A'; 43];
        for position in 0..candidate.len() {
            for byte in 0..=127u8 {
                candidate[position] = byte;
                let value = std::str::from_utf8(&candidate).unwrap();
                assert_eq!(
                    validate(value),
                    HOME_ALPHABET.contains(&byte),
                    "position {position}, ASCII {byte}"
                );
            }
            candidate[position] = b'A';
        }

        reject_multibyte_characters(validate, 43);
    }
}

#[test]
fn ledger_binding_keeps_home_identity_bytes_and_invalid_evidence() {
    let home = format!("_{}-", "A".repeat(41));
    let wire = json!({
        "format": "runtime-ledger-binding-v1",
        "sandbox_id": "fixture-sandbox",
        "home_identity": home,
        "generation": 1,
        "boot_id": "a".repeat(32),
        "roots_sha256": "b".repeat(64),
        "source_format": "v1",
        "archive_id": "00000000-0000-0000-0000-000000000001",
        "maintenance_id": "fixture-maintenance",
        "maintenance_epoch": 2,
        "sandbox_revision": 3,
        "candidate_sha256": "e".repeat(64),
        "recovery_sha256": "c".repeat(64),
        "exclusion_receipt_sha256": "d".repeat(64),
    });
    let binding: LedgerBindingV1 = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(binding.home_identity, home);
    assert_eq!(binding.validate(), Ok(()));

    let bytes = serde_json::to_vec_pretty(&wire).unwrap();
    let artifact = LedgerBindingArtifactV1::parse_for(&bytes, &binding).unwrap();
    assert_eq!(artifact.binding(), &binding);
    assert_eq!(artifact.original_bytes(), bytes.as_slice());

    for invalid_home in ["A".repeat(42), format!("{}+", "A".repeat(42))] {
        let mut invalid = binding.clone();
        invalid.home_identity = invalid_home.clone();
        assert_eq!(
            invalid.validate(),
            Err(LedgerBindingRefusal::InvalidEvidence)
        );
        assert_eq!(
            invalid.validate_for(&binding),
            Err(LedgerBindingRefusal::InvalidEvidence)
        );
        assert_eq!(
            invalid.binding_sha256(),
            Err(LedgerBindingRefusal::InvalidEvidence)
        );

        let mut invalid_wire = wire.clone();
        invalid_wire["home_identity"] = json!(invalid_home);
        let bytes = serde_json::to_vec(&invalid_wire).unwrap();
        assert!(matches!(
            LedgerBindingArtifactV1::parse(&bytes),
            Err(LedgerBindingRefusal::InvalidEvidence)
        ));
        assert!(matches!(
            LedgerBindingArtifactV1::parse_for(&bytes, &binding),
            Err(LedgerBindingRefusal::InvalidEvidence)
        ));
    }
}

#[test]
fn dns_label_keeps_exact_label_grammar() {
    check_label_grammar(model::dns_label);
}

#[test]
fn pod_uid_keeps_exact_label_grammar() {
    check_label_grammar(runtime_bootstrap::valid_pod_uid);
}

fn check_label_grammar(validate: fn(&str) -> bool) {
    let cases = [
        ("", false),
        ("a", true),
        ("0", true),
        ("-", false),
        ("aa", true),
        ("a-", false),
        ("-a", false),
        ("a--z", true),
        ("a.b", false),
        ("a_b", false),
        ("A-a", false),
        ("a-A", false),
        (" a", false),
        ("a ", false),
        ("a\0a", false),
    ];
    for (value, expected) in cases {
        assert_eq!(validate(value), expected, "input {value:?}");
    }

    for length in 0..=65 {
        let value = "9".repeat(length);
        assert_eq!(
            validate(&value),
            (1..=63).contains(&length),
            "length {length}"
        );
    }

    let mut candidate = [b'0'; 63];
    for length in [1, 2, 3, 63] {
        let bytes = &mut candidate[..length];
        for position in 0..length {
            let is_interior = position != 0 && position != length - 1;
            for byte in 0..=127u8 {
                bytes[position] = byte;
                let value = std::str::from_utf8(bytes).unwrap();
                let expected = LOWER_ALPHANUMERIC.contains(&byte) || (is_interior && byte == b'-');
                assert_eq!(
                    validate(value),
                    expected,
                    "length {length}, position {position}, ASCII {byte}"
                );
            }
            bytes[position] = b'0';
        }
    }

    reject_multibyte_characters(validate, 63);
}

fn reject_multibyte_characters(validate: fn(&str) -> bool, width: usize) {
    for character in ["é", "中", "🦀"] {
        let padding = width - character.len();
        for left in [0, padding / 2, padding] {
            let value = format!(
                "{}{character}{}",
                "a".repeat(left),
                "0".repeat(padding - left)
            );
            assert_eq!(value.len(), width);
            assert!(!validate(&value), "input {value:?}");
        }
    }
}
