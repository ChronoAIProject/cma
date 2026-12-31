use cma_runtime_wire::{
    agent::{AgentHomeRequest, AgentSkill, AgentSlot},
    agent_skill_install::{AgentSkillInstallReceipt, AgentSkillInstallRequest, AgentSkillUpgrade},
    runtime_ledger_maintenance::{LedgerBindingV1, LedgerSourceFormatV1},
};
use serde::de::DeserializeOwned;
use std::fmt::Debug;

fn errors<T: DeserializeOwned + Debug>(cases: &[(&str, &str)]) {
    for &(literal, expected) in cases {
        assert_eq!(
            serde_json::from_str::<T>(literal).unwrap_err().to_string(),
            expected
        );
    }
}

#[test]
fn retained_agent_and_ledger_decoders_keep_exact_refusals() {
    errors::<AgentSlot>(&[(
        "9",
        r#"invalid type: integer `9`, expected a string at line 1 column 1"#,
    )]);
    errors::<AgentSkill>(&[
        (
            r#"{"unexpected":0}"#,
            r#"unknown field `unexpected`, expected one of `id`, `name`, `version`, `archive_sha256`, `source_url` at line 1 column 13"#,
        ),
        (
            r#"{"id":"review"}"#,
            r#"missing field `archive_sha256` at line 1 column 15"#,
        ),
        (
            r#"{"id":"first","id":"second"}"#,
            r#"duplicate field `id` at line 1 column 18"#,
        ),
        (
            r#"{"id":42}"#,
            r#"invalid type: integer `42`, expected a string at line 1 column 8"#,
        ),
    ]);
    errors::<AgentSkillInstallRequest>(&[
        (
            r#"{"unexpected":0}"#,
            r#"unknown field `unexpected`, expected one of `operation_id`, `request_sha256`, `agent_id`, `skill`, `upgrade` at line 1 column 13"#,
        ),
        (
            r#"{"operation_id":"install"}"#,
            r#"missing field `request_sha256` at line 1 column 26"#,
        ),
        (
            r#"{"operation_id":"first","operation_id":"second"}"#,
            r#"duplicate field `operation_id` at line 1 column 38"#,
        ),
        (
            r#"{"operation_id":42}"#,
            r#"invalid type: integer `42`, expected a string at line 1 column 18"#,
        ),
    ]);
    errors::<AgentSkillUpgrade>(&[
        (
            r#"{"unexpected":0}"#,
            r#"unknown field `unexpected`, expected one of `sequence`, `previous`, `previous_receipt` at line 1 column 13"#,
        ),
        (
            r#"{"sequence":1}"#,
            r#"missing field `previous` at line 1 column 14"#,
        ),
        (
            r#"{"sequence":1,"sequence":2}"#,
            r#"duplicate field `sequence` at line 1 column 24"#,
        ),
        (
            r#"{"sequence":"wrong"}"#,
            r#"invalid type: string "wrong", expected u64 at line 1 column 19"#,
        ),
    ]);
    errors::<AgentSkillInstallReceipt>(&[
        (
            r#"{"unexpected":0}"#,
            r#"unknown field `unexpected`, expected one of `operation_id`, `request_sha256`, `agent_id`, `skill_id`, `archive_sha256` at line 1 column 13"#,
        ),
        (
            r#"{"operation_id":"install"}"#,
            r#"missing field `request_sha256` at line 1 column 26"#,
        ),
        (
            r#"{"operation_id":"first","operation_id":"second"}"#,
            r#"duplicate field `operation_id` at line 1 column 38"#,
        ),
        (
            r#"{"operation_id":42}"#,
            r#"invalid type: integer `42`, expected a string at line 1 column 18"#,
        ),
    ]);
    errors::<LedgerSourceFormatV1>(&[
        (
            r#""v3""#,
            r#"unknown variant `v3`, expected `v1` or `v2` at line 1 column 4"#,
        ),
        ("9", r#"expected value at line 1 column 1"#),
    ]);
    errors::<LedgerBindingV1>(&[
        (
            r#"{"unexpected":0}"#,
            r#"unknown field `unexpected`, expected one of `format`, `sandbox_id`, `home_identity`, `generation`, `boot_id`, `roots_sha256`, `source_format`, `archive_id`, `maintenance_id`, `maintenance_epoch`, `sandbox_revision`, `candidate_sha256`, `recovery_sha256`, `exclusion_receipt_sha256` at line 1 column 13"#,
        ),
        ("{}", r#"missing field `format` at line 1 column 2"#),
        (
            r#"{"format":"runtime-ledger-binding-v1","format":"runtime-ledger-binding-v1"}"#,
            r#"duplicate field `format` at line 1 column 46"#,
        ),
        (
            r#"{"format":42}"#,
            r#"invalid type: integer `42`, expected a string at line 1 column 12"#,
        ),
        (
            r#"{"format":"wrong"}"#,
            r#"invalid ledger binding field at line 1 column 18"#,
        ),
    ]);
    errors::<AgentHomeRequest>(&[
        (
            r#"{"unexpected":0}"#,
            r#"unknown field `unexpected`, expected one of `operation_id`, `request_sha256`, `options`, `system_prompt`, `skills` at line 1 column 13"#,
        ),
        (
            r#"{"operation_id":"home"}"#,
            r#"missing field `request_sha256` at line 1 column 23"#,
        ),
        (
            r#"{"operation_id":"first","operation_id":"second"}"#,
            r#"duplicate field `operation_id` at line 1 column 38"#,
        ),
        (
            r#"{"operation_id":42}"#,
            r#"invalid type: integer `42`, expected a string at line 1 column 18"#,
        ),
    ]);
}

#[test]
fn retained_agent_slot_and_skill_keep_literal_bytes() {
    let slot: AgentSlot = serde_json::from_str(r#""worker-a""#).unwrap();
    assert_eq!(slot.as_str(), "worker-a");
    assert_eq!(serde_json::to_string(&slot).unwrap(), r#""worker-a""#);
    assert_eq!(AgentSlot::new(" slot-é ").as_str(), " slot-é ");
    assert_eq!(AgentSlot::new(String::new()).as_str(), "");

    for literal in [
        r#"{"id":"review","archive_sha256":"ab","source_url":"https://fixture.example/archive"}"#,
        r#"{"id":"review","name":"Review","version":"7","archive_sha256":"ab","source_url":"https://fixture.example/archive"}"#,
    ] {
        let skill: AgentSkill = serde_json::from_str(literal).unwrap();
        assert_eq!(skill.id, "review");
        assert_eq!(serde_json::to_string(&skill).unwrap(), literal);
    }
}

#[test]
fn permission_locator_preserves_text_and_redacts_diagnostics() {
    use cma_runtime_wire::PermissionLocator;

    let text = " /permission/é ";
    let locator = PermissionLocator::new(text);
    assert_eq!(locator.as_str(), text);
    assert_eq!(format!("{locator:?}"), "PermissionLocator(<opaque>)");
    let encoded = r#"" /permission/é ""#;
    assert_eq!(serde_json::to_string(&locator).unwrap(), encoded);
    assert_eq!(
        serde_json::from_str::<PermissionLocator>(encoded).unwrap(),
        locator
    );
    assert_eq!(
        serde_json::from_str::<PermissionLocator>("42")
            .unwrap_err()
            .to_string(),
        "invalid type: integer `42`, expected a string at line 1 column 2"
    );
}

#[test]
fn runtime_credential_keeps_transparent_text_and_redacted_debug() {
    use cma_runtime_wire::RuntimeCredential;

    let credential = RuntimeCredential::new(" fixture-é ");
    assert_eq!(credential.expose(), " fixture-é ");
    assert_eq!(RuntimeCredential::from(" fixture-é "), credential);
    assert_eq!(
        RuntimeCredential::from(String::from(" fixture-é ")),
        credential
    );
    assert_eq!(format!("{credential:?}"), "RuntimeCredential(<redacted>)");
    let encoded = r#"" fixture-é ""#;
    assert_eq!(serde_json::to_string(&credential).unwrap(), encoded);
    assert_eq!(
        serde_json::from_str::<RuntimeCredential>(encoded).unwrap(),
        credential
    );
}

#[test]
fn absent_owner_record_requires_an_empty_body() {
    use cma_runtime_wire::owner_protocol::SandboxOwnerRecord;

    let wire = r#"{"state":"absent"}"#;
    let absent = serde_json::from_str::<SandboxOwnerRecord>(wire).unwrap();
    assert_eq!(absent, SandboxOwnerRecord::Absent);
    assert_eq!(serde_json::to_string(&absent).unwrap(), wire);

    let error = serde_json::from_value::<SandboxOwnerRecord>(serde_json::json!({
        "state": "absent",
        "retired": false,
    }))
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "unknown field `retired`, there are no fields"
    );
}
