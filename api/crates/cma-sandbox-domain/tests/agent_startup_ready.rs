use cma_sandbox_domain::agent_startup_ready::AgentStartupReady;
use cma_types::{operation_keys::DeterministicKeyTree, AgentId};
use serde_json::json;

#[test]
fn startup_ready_keeps_its_persisted_receipt_fields() {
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
    let ready = serde_json::to_value(&proof).unwrap();
    assert_eq!(
        ready,
        json!({
            "agent_id": "agt_test",
            "effect_key": proof.effect_key,
            "open_request_sha256": "ab01".repeat(16),
            "authority_fence": 7,
            "runtime_generation": 3,
            "conversation_id": "conversation-1",
            "worktree_path": "/home/cma/test",
            "worktree_branch": "cma/wt-1",
            "worktree_base_commit": "base",
        })
    );
    assert_eq!(
        serde_json::from_value::<AgentStartupReady>(ready.clone()).unwrap(),
        proof
    );
    let mut extra = ready.clone();
    extra["extra"] = json!(true);
    assert_eq!(
        serde_json::from_value::<AgentStartupReady>(extra).unwrap(),
        proof
    );
    let mut missing = ready;
    missing
        .as_object_mut()
        .unwrap()
        .remove("open_request_sha256");
    assert!(serde_json::from_value::<AgentStartupReady>(missing).is_err());
}
