use cma_runtime_wire::home_volume;

#[test]
fn volume_identifier_keeps_byte_limit_and_unicode_edges() {
    for accepted in ["x", "a b", "é", &"é".repeat(128), &"x".repeat(256)] {
        assert!(home_volume::identifier(accepted), "{accepted:?}");
    }
    for refused in [
        "",
        " x",
        "x ",
        "\u{a0}x",
        "x\u{2000}",
        "x\u{1f}y",
        "x\u{7f}y",
        "x\u{9f}y",
        &"é".repeat(129),
        &"x".repeat(257),
    ] {
        assert!(!home_volume::identifier(refused), "{refused:?}");
    }
}

#[test]
fn ledger_uuid_keeps_only_the_canonical_non_nil_form() {
    use cma_runtime_wire::runtime_ledger_maintenance::LedgerBindingV1;

    let fixture = r#"{"format":"runtime-ledger-binding-v1","sandbox_id":"s","home_identity":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","generation":1,"boot_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","roots_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","source_format":"v1","archive_id":"00000000-0000-0000-0000-00000000000a","maintenance_id":"m","maintenance_epoch":1,"sandbox_revision":1,"candidate_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","recovery_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","exclusion_receipt_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;
    let binding: LedgerBindingV1 = serde_json::from_slice(fixture.as_bytes()).unwrap();
    assert_eq!(binding.validate(), Ok(()));
    for invalid in [
        "00000000-0000-0000-0000-000000000000",
        "00000000-0000-0000-0000-00000000000A",
        "0000000000000000000000000000000a",
        "{00000000-0000-0000-0000-00000000000a}",
        "00000000-0000-00000000-0000-0000000a",
        "00000000-0000-0000-0000-00000000000g",
    ] {
        let bytes = fixture.replace("00000000-0000-0000-0000-00000000000a", invalid);
        assert!(serde_json::from_slice::<LedgerBindingV1>(bytes.as_bytes()).is_err());
        let rejected = LedgerBindingV1 {
            archive_id: invalid.into(),
            ..binding.clone()
        };
        assert!(rejected.validate().is_err());
    }
}
