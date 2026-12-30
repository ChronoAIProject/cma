use cma_sandbox_domain::agent_startup_ready::AgentStartupReady;
use cma_sandbox_domain::original_open_receipt::OriginalOpenReceipt;
use cma_types::{operation_keys::DeterministicKeyTree, AgentId};
use serde_json::json;

const AT: &str = "2026-01-02T03:04:05Z";

#[test]
fn original_open_keeps_the_startup_fence_and_conversation() {
    let agent_id = AgentId("agt_test".into());
    let operation_id = "start-agent";
    let effect_key = DeterministicKeyTree::new(agent_id.as_str(), operation_id, 4)
        .supervisor_operation_key("open_agent_complete")
        .as_str()
        .to_owned();
    let proof = AgentStartupReady {
        agent_id: agent_id.clone(),
        effect_key,
        open_request_sha256: "ab01".repeat(16),
        authority_fence: 7,
        runtime_generation: 3,
        conversation_id: "conversation-1".into(),
        worktree_path: "/home/cma/test".into(),
        worktree_branch: "cma/wt-1".into(),
        worktree_base_commit: "base".into(),
    };
    let receipt =
        OriginalOpenReceipt::from_startup(operation_id.into(), 4, &proof, AT.into()).unwrap();
    assert_eq!(
        receipt.startup_evidence(),
        Some((operation_id, 4, "conversation-1"))
    );
    assert!(receipt.matches(&agent_id, "conversation-1"));
    assert!(!receipt.matches(&agent_id, "conversation-2"));
    assert!(OriginalOpenReceipt::from_startup(operation_id.into(), 8, &proof, AT.into()).is_none());

    let wire = serde_json::to_value(&receipt).unwrap();
    assert_eq!(
        wire["startup"],
        json!({
            "operation_id": "start-agent",
            "originating_fence": 4,
            "conversation_id": "conversation-1"
        })
    );
    assert_eq!(
        serde_json::from_value::<OriginalOpenReceipt>(wire).unwrap(),
        receipt
    );

    let legacy = OriginalOpenReceipt::new(
        "agent:agt_test:open:v1".into(),
        "ab01".repeat(16),
        AT.into(),
    );
    assert_eq!(legacy.startup_evidence(), None);
    assert!(serde_json::to_value(&legacy)
        .unwrap()
        .get("startup")
        .is_none());
}
