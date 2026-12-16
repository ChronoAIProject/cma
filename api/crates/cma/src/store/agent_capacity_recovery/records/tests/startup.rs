use super::super::*;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::sandbox::store::AgentStartupReady;

fn numbered() -> (Agent, StoredRecovery) {
    let mut current = test_support::agent();
    let mut work = test_support::work();
    let effect_key = DeterministicKeyTree::new(current.id.as_str(), "start-agent", 4)
        .supervisor_operation_key("open_agent_complete")
        .as_str()
        .to_owned();
    let proof = AgentStartupReady {
        agent_id: current.id.clone(),
        worktree_branch: format!("cma/wt-1-{effect_key}"),
        worktree_path: "/home/cma/project/.worktrees/wt-1".into(),
        worktree_base_commit: "e".repeat(40),
        effect_key,
        open_request_sha256: "b".repeat(64),
        authority_fence: 5,
        runtime_generation: 1,
        conversation_id: work.target.conversation_id.clone(),
    };
    let open = OriginalOpenReceipt::from_startup(
        "start-agent".into(),
        4,
        &proof,
        test_support::NOW.into(),
    )
    .unwrap();
    current.work.original_open = Some(open.clone());
    work.target.original_open = open;
    let stored = StoredRecovery::new(&current, work, &[], test_support::NOW).unwrap();
    (current, stored)
}

#[test]
fn numbered_open_roundtrips_the_exact_publication_through_the_frozen_carrier() {
    let (agent, original) = numbered();
    let row = encode(&original).unwrap();
    let packed = row
        .get_document("work")
        .unwrap()
        .get_document("target")
        .unwrap()
        .get_document("original_open")
        .unwrap();
    assert_eq!(packed.len(), 4);
    assert!(!packed.contains_key("startup"));
    let stored = decode(row.clone(), &agent).unwrap();
    assert_eq!(stored, original);
    assert_eq!(
        encode(&stored).unwrap().to_vec().unwrap(),
        row.to_vec().unwrap()
    );
    assert_eq!(
        stored.result.digest(&stored.work).unwrap(),
        original.result.digest(&original.work).unwrap()
    );
    assert_eq!(
        stored.work.admission_identity().unwrap(),
        original.work.admission_identity().unwrap()
    );
}

#[test]
fn numbered_open_rejects_missing_mismatched_or_forged_current_evidence() {
    let (agent, original) = numbered();
    let row = encode(&original).unwrap();
    for case in 0..8 {
        let mut other = agent.clone();
        let receipt = other.work.original_open.as_mut().unwrap();
        match case {
            0 => other.work.original_open = None,
            1 => other.id = layer2_core::AgentId("another-agent".into()),
            2 => other.creation_key.push('x'),
            3 => other.creation_fingerprint = "b".repeat(64),
            4 => other.conversation.conversation_id = Some("other".into()),
            5 => receipt.request_sha256 = "c".repeat(64),
            6 => receipt.completed_at = "2026-11-10T00:00:00Z".into(),
            _ => receipt.operation_id = "d".repeat(64),
        }
        assert!(decode(row.clone(), &other).is_err(), "case {case}");
    }
    let mut forged = agent;
    let original = forged.work.original_open.take().unwrap();
    forged.work.original_open = Some(retained_open(&original));
    assert!(decode(row, &forged).is_err());
}
