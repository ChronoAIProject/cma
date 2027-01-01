//! Codex's pinned recovery protocol and exact readiness evidence.
use cma_runtime_wire::{
    byte_sink::digest_matches, runtime::RuntimeHandle, runtime_failure::WireValueError,
    runtime_status::RuntimeStatusRequest,
};
use cma_sandbox_contract::runtime_recovery::{
    RecoveryConversationHistory, RuntimeRecoveryInspection, RuntimeRecoveryInspectionRequest,
    RuntimeRecoveryQuiescenceRequest,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::{
    history_policy::{
        codex_history_bijection, codex_history_count, CodexHistoryKey, CodexHistoryRow,
    },
    recovery_policy::{
        codex_recovery_agent, codex_recovery_agent_unseen, codex_recovery_boot,
        codex_recovery_cardinality, codex_recovery_idle_shape, codex_recovery_inspection_shape,
        codex_recovery_ledger_count, codex_recovery_plan_shape, codex_recovery_plan_size,
        codex_recovery_quiesce_id,
    },
};
use cma_runtime_wire::provider_finality::digest;

type Result<T> = std::result::Result<T, WireValueError>;
type RecoveryRequest = RuntimeRecoveryInspectionRequest<RuntimeHandle, RuntimeStatusRequest>;
type QuiescenceRequest = RuntimeRecoveryQuiescenceRequest<RuntimeHandle, RuntimeStatusRequest>;

pub const RECOVERY_SCRIPT: &str = concat!(
    include_str!("recovery_io.py"),
    "\n",
    include_str!("recovery_ledger.py"),
    "\n",
    include_str!("recovery.py")
);
pub const RECOVERY_LIMIT: usize = 64 * 1024;

// formal: core — Encode the exact provider command input and enforce its byte bound. | Serde JSON | Keep the original encoding error or apply the checked size rule to the encoded buffer. | codex::recovery_policy::codex_recovery_plan_size
pub fn checked_command_input(input: &Value) -> Result<Vec<u8>> {
    let input = serde_json::to_vec(input).map_err(|_| invalid())?;
    if codex_recovery_plan_size(input.len()) {
        Ok(input)
    } else {
        Err(invalid())
    }
}

// formal: core — Bind the reported inspection and exact plan to the original request. | Serde JSON and SHA-256 library | Compare the actual decoded records and computed plan digest before returning ordered histories. | codex::recovery_policy::codex_recovery_inspection_shape
pub fn checked_inspection(
    request: &RecoveryRequest,
    input: &Value,
    output: Value,
) -> Result<RuntimeRecoveryInspection> {
    let plan = output.get("plan").ok_or_else(invalid)?.clone();
    let idle_required = codex_recovery_inspection_shape(
        output["status"].as_str(),
        plan["runtime"] == input["runtime"],
        plan["agents"] == input["agents"],
        input["action"].as_str(),
    )
    .ok_or_else(invalid)?;
    if idle_required && !valid_idle_ledger(&plan) {
        return Err(invalid());
    }
    let digest = plan_digest(&plan)?;
    if !digest_matches(output["planSha256"].as_str().ok_or_else(invalid)?, &digest) {
        return Err(invalid());
    }
    let histories = checked_histories(request, &plan["histories"])?;
    Ok(RuntimeRecoveryInspection {
        provider_plan: plan,
        provider_plan_sha256: digest,
        histories,
        // A live supervisor is present. Empty pending Workspace recovery
        // needs separate provider absence evidence and must not use this.
        runtime_process_absent: false,
    })
}

// formal: core — Qualify exact idle-ledger format and observed counts. | codex::recovery_policy::codex_recovery_ledger_count
fn valid_idle_ledger(plan: &Value) -> bool {
    let ledger = &plan["idleLedger"];
    codex_recovery_idle_shape(plan["idleReopen"].as_bool(), ledger["format"].as_str())
        && ledger["sha256"].as_str().is_some_and(digest)
        && ledger["journals"]
            .as_u64()
            .zip(ledger["authorities"].as_u64())
            .is_some_and(|(journals, authorities)| {
                codex_recovery_ledger_count(journals, authorities)
            })
}

// formal: core — Admit the original status identity, boot and bounded, distinct requested conversations before forming the wire request. | Wire status validator and UUID parser | Keep the original UUID spelling and reject a repeated Agent before publishing the request. | codex::recovery_policy::codex_recovery_agent_unseen
pub fn recovery_input(request: &RecoveryRequest) -> Result<Value> {
    request.identity.validate()?;
    if !codex_recovery_boot(request.boot_id.as_bytes())
        || !codex_recovery_cardinality(request.conversations.len())
    {
        return Err(invalid());
    }
    let mut agents = Vec::new();
    for item in &request.conversations {
        if !codex_recovery_agent(item.agent_id.as_bytes())
            || uuid::Uuid::parse_str(&item.conversation_id).is_err()
            || !codex_recovery_agent_unseen(&agents, &item.agent_id)
        {
            return Err(invalid());
        }
        agents.push(item.agent_id.as_str());
    }
    Ok(json!({
        "version": 1, "action": "inspect",
        "runtime": {
            "sandboxId": request.identity.sandbox_id,
            "homeIdentity": request.identity.home_identity,
            "generation": request.identity.generation,
            "bootId": request.boot_id,
        },
        "agents": request.conversations,
    }))
}

// formal: core — Encode the supplied plan, qualify its original object shape and byte bound, and render its digest. | Serde JSON and SHA-256 library | The checked shape qualifies the actual object and buffer before hashing. | codex::recovery_policy::codex_recovery_plan_shape
pub fn plan_digest(plan: &Value) -> Result<String> {
    let bytes = serde_json::to_vec(plan).map_err(|_| invalid())?;
    if !codex_recovery_plan_shape(plan.as_object().map(|object| object.len()), bytes.len()) {
        return Err(invalid());
    }
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

// formal: core — Keep exactly one valid history per original key and return the provider's observed order. | Serde JSON | Decode the actual records, then compare both rosters with the checked rule. | codex::history_policy::codex_history_bijection
pub fn checked_histories(
    request: &RecoveryRequest,
    value: &Value,
) -> Result<Vec<RecoveryConversationHistory>> {
    let histories = value.as_array().ok_or_else(invalid)?;
    // An exact set cannot have more unique histories than issued entries.
    if !codex_history_count(request.conversations.len(), histories.len()) {
        return Err(invalid());
    }
    let expected = request
        .conversations
        .iter()
        .map(|item| CodexHistoryKey {
            agent: item.agent_id.as_str(),
            conversation: item.conversation_id.as_str(),
        })
        .collect::<Vec<_>>();
    let mut actual = Vec::new();
    for history in histories {
        let agent = history["agentId"].as_str().ok_or_else(invalid)?;
        let conversation = history["conversationId"].as_str().ok_or_else(invalid)?;
        let digest = history["historySha256"].as_str().ok_or_else(invalid)?;
        actual.push(CodexHistoryRow {
            key: CodexHistoryKey {
                agent,
                conversation,
            },
            digest,
        });
    }
    if !codex_history_bijection(&expected, &actual) {
        return Err(invalid());
    }
    Ok(actual
        .into_iter()
        .map(|row| RecoveryConversationHistory {
            agent_id: row.key.agent.into(),
            conversation_id: row.key.conversation.into(),
            history_sha256: row.digest.into(),
        })
        .collect())
}

// formal: core — Qualify the operation spelling and same original plan before projecting a quiescence command. | Serde JSON and SHA-256 library | Keep exact source and Agent evidence and carry the original admitted plan. | codex::recovery_policy::codex_recovery_quiesce_id
pub fn checked_quiescence_input(request: &QuiescenceRequest) -> Result<Value> {
    let mut input = recovery_input(&request.source)?;
    if !codex_recovery_quiesce_id(&request.operation_id)
        || !digest_matches(
            &request.provider_plan_sha256,
            &plan_digest(&request.provider_plan)?,
        )
        || request.provider_plan["runtime"] != input["runtime"]
        || request.provider_plan["agents"] != input["agents"]
    {
        return Err(invalid());
    }
    input["action"] = json!("quiesce");
    input["operationId"] = json!(request.operation_id);
    input["expectedPlan"] = request.provider_plan.clone();
    Ok(input)
}

// formal: no decision — Construct the original scoped recovery refusal.
fn invalid() -> WireValueError {
    WireValueError::Rejected("original runtime recovery evidence is incomplete or changed".into())
}

// formal: blocked — Render the original fixed recovery script with the checked original input. | Serde JSON and the checked input byte bound | Preserve the original fixed interpreter and argument allocation, then encode and qualify its input. | codex::recovery::command_tests::codex_command_has_the_original_script_and_payload
pub fn command(input: &Value) -> Result<crate::hosted::RuntimeRecoveryCommand> {
    Ok(crate::hosted::RuntimeRecoveryCommand {
        program: "/usr/bin/python3".into(),
        args: vec!["-I".into(), "-c".into(), RECOVERY_SCRIPT.into()],
        input: checked_command_input(input)?,
    })
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn codex_command_has_the_original_script_and_payload() {
        let input = json!({"action": "fixture"});
        let sent = command(&input).unwrap();
        assert_eq!(sent.program, "/usr/bin/python3");
        assert_eq!(sent.args, ["-I", "-c", RECOVERY_SCRIPT]);
        assert_eq!(sent.input, checked_command_input(&input).unwrap());
        assert!(command(&json!({"fixture": "a".repeat(RECOVERY_LIMIT)})).is_err());
    }
}
