use cma_runtime_wire::{runtime::RuntimeHandle, runtime_status::RuntimeStatusRequest};
use cma_sandbox_adapter::codex_recovery::{checked_histories, recovery_input};
use cma_sandbox_adapter::{codex_history_policy::*, codex_recovery_policy::*};
use cma_sandbox_contract::runtime_recovery::{
    RecoveryConversation, RuntimeRecoveryInspectionRequest,
};
use serde_json::json;

#[test]
fn codex_recovery_policy_boundaries() {
    assert!(codex_recovery_boot(&[b'a'; 32]));
    assert!(!codex_recovery_boot(&[b'a'; 31]));
    assert!(!codex_recovery_boot(&[b'A'; 32]));
    assert!(codex_recovery_agent(
        b"agt_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(!codex_recovery_agent(
        b"agt-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
    ));
    assert!(codex_recovery_cardinality(16));
    assert!(!codex_recovery_cardinality(17));
    assert!(codex_recovery_ledger_count(127, 1));
    assert!(!codex_recovery_ledger_count(127, 2));
    assert!(!codex_recovery_ledger_count(u64::MAX, 1));
    assert!(codex_recovery_plan_size(65536));
    assert!(!codex_recovery_plan_size(65537));
    assert!(codex_recovery_plan_shape(Some(1), 65536));
    assert!(!codex_recovery_plan_shape(Some(0), 1));
    assert!(codex_recovery_quiesce_id(" "));
    assert!(codex_recovery_quiesce_id(&"a".repeat(256)));
    assert!(!codex_recovery_quiesce_id(&"a".repeat(257)));
    assert!(!codex_recovery_quiesce_id("some\u{0080}control"));
    assert!(codex_recovery_agent_unseen(&["first", "second"], "third"));
    assert!(!codex_recovery_agent_unseen(&["first", "second"], "second"));
    assert!(codex_recovery_idle_shape(
        Some(true),
        Some("legacy_v1_unused_process_scope")
    ));
    assert!(!codex_recovery_idle_shape(
        Some(false),
        Some("legacy_v1_unused_process_scope")
    ));
    assert_eq!(
        codex_recovery_inspection_shape(Some("inspected"), true, true, Some("inspect_idle")),
        Some(true),
    );
    assert_eq!(
        codex_recovery_inspection_shape(Some("inspected"), true, false, Some("inspect_idle")),
        None,
    );
    assert!(codex_recovery_quiesced(
        Some("quiesced"),
        "issued",
        Some("issued")
    ));
    assert!(!codex_recovery_quiesced(Some("quiesced"), "issued", None));
    assert!(matches!(
        codex_recovery_reason("history_missing"),
        CodexRecoveryReason::MissingHistory,
    ));
    assert!(matches!(
        codex_recovery_reason("history_mismatch"),
        CodexRecoveryReason::Ineligible,
    ));
    assert!(matches!(
        codex_recovery_reply(Some(1), Some("refused"), Some("deadline"), Some("inspect")),
        CodexRecoveryReply::Retry(CodexRecoveryReason::Deadline),
    ));
    assert!(matches!(
        codex_recovery_reply(
            Some(1),
            Some("refused"),
            Some("deadline"),
            Some("inspect_idle")
        ),
        CodexRecoveryReply::Refused(CodexRecoveryReason::Deadline),
    ));
    assert!(matches!(
        codex_recovery_reply(Some(2), Some("refused"), Some("deadline"), Some("inspect")),
        CodexRecoveryReply::Malformed,
    ));
    assert!(matches!(
        codex_recovery_boot_status("issued", "changed", true),
        CodexRecoveryBootStatus::ChangedBoot,
    ));
    assert!(matches!(
        codex_recovery_boot_status("issued", "issued", true),
        CodexRecoveryBootStatus::RestorePending,
    ));

    let key = CodexHistoryKey {
        agent: "agent",
        conversation: "first",
    };
    let other = CodexHistoryKey {
        agent: "agent",
        conversation: "second",
    };
    let proof = "a".repeat(64);
    let actual = [
        CodexHistoryRow {
            key: other,
            digest: &proof,
        },
        CodexHistoryRow {
            key,
            digest: &proof,
        },
    ];
    assert!(codex_history_count(16, 16));
    assert!(!codex_history_count(16, 17));
    assert!(codex_history_membership(&[other, key], key));
    assert!(!codex_history_membership(&[other], key));
    assert!(!codex_history_readback_prefix(&actual, key, 1));
    assert!(codex_history_readback_prefix(&actual, key, 2));
    assert!(!codex_history_readback_prefix(&actual, key, 3));
    assert!(codex_history_bijection(&[key, other], &actual));
    assert!(!codex_history_bijection(&[key], &actual));
    assert!(!codex_history_bijection(&[key, other], &actual[..1]));
    assert!(!codex_history_bijection(
        &[key, other],
        &[
            CodexHistoryRow {
                key,
                digest: &proof
            },
            CodexHistoryRow {
                key,
                digest: &proof
            }
        ],
    ));
}

#[test]
fn codex_recovery_keeps_provider_history_order_and_rejects_late_duplicates() {
    let first = RecoveryConversation {
        agent_id: format!("agt_{}", "a".repeat(32)),
        conversation_id: "019a2c89-0100-7000-8000-000000000001".into(),
    };
    let second = RecoveryConversation {
        agent_id: format!("agt_{}", "b".repeat(32)),
        conversation_id: "019a2c89-0100-7000-8000-000000000002".into(),
    };
    let mut request = RuntimeRecoveryInspectionRequest {
        runtime: RuntimeHandle::new("fixture-runtime"),
        identity: RuntimeStatusRequest {
            sandbox_id: "fixture-sandbox".into(),
            generation: 7,
            home_identity: "b".repeat(43),
        },
        boot_id: "c".repeat(32),
        conversations: vec![first.clone(), second.clone()],
    };
    let first_row = json!({
        "agentId": first.agent_id,
        "conversationId": first.conversation_id,
        "historySha256": "d".repeat(64),
    });
    let second_row = json!({
        "agentId": second.agent_id,
        "conversationId": second.conversation_id,
        "historySha256": "e".repeat(64),
    });
    let history =
        checked_histories(&request, &json!([second_row.clone(), first_row.clone()])).unwrap();
    assert_eq!(
        history
            .iter()
            .map(|row| row.agent_id.as_str())
            .collect::<Vec<_>>(),
        [second.agent_id.as_str(), first.agent_id.as_str()],
    );
    assert_eq!(history[0].history_sha256, "e".repeat(64));
    assert!(checked_histories(&request, &json!([first_row.clone(), first_row])).is_err());
    assert!(checked_histories(&request, &json!([second_row])).is_err());
    assert!(recovery_input(&request).is_ok());
    request.conversations[1].agent_id = first.agent_id;
    assert!(recovery_input(&request).is_err());
}
