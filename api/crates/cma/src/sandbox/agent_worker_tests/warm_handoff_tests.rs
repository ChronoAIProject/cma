use super::startup_scheduling_tests::{claim_memory_startup, memory_startup_receipt};
use super::*;
use layer2_core::sandbox::store::AgentStartupPublication;

#[tokio::test]
async fn prepared_native_session_reaches_ready_through_owned_home_intent() {
    let skills = ScriptedSkills::new([Ok(vec![])]);
    let harness = Harness::with_upgrade_support(skills.clone()).await;
    let mut admitted = harness.admit("prepared-handoff", vec![]).await;
    let revision = admitted.revision;
    admitted.work.resolved_skills = Some(Vec::new());
    admitted.revision += 1;
    harness
        .store
        .save_agent(revision, admitted.clone())
        .await
        .unwrap();

    harness.backend.record_receiver_observations();
    let claim = claim_memory_startup(&harness, &admitted).await;
    let proof = memory_startup_receipt(&harness, &claim).await;
    let pending = harness.stored(&admitted.id).await;
    assert_eq!(pending.status, AgentStatus::Starting);
    assert!(pending.conversation.conversation_id.is_none());
    assert_eq!(pending.work.resolved_skills, Some(Vec::new()));
    let now = rfc3339_at(SystemTime::now());
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &now)
            .await
            .unwrap(),
        AgentStartupPublication::Committed
    );
    assert_eq!(
        harness
            .store
            .publish_startup_ready(&claim, &proof, &now)
            .await
            .unwrap(),
        AgentStartupPublication::Replayed
    );
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(proof.conversation_id.as_str())
    );
    let opens = harness.backend.open_agent_complete_observations();
    assert_eq!(opens.len(), 1);
    let open = &opens[0];
    assert_eq!(open.request.request.rt_op_id, proof.effect_key);
    assert_eq!(
        layer2_core::profiles::content_digest(&open.request.request).unwrap(),
        proof.open_request_sha256
    );
    assert_eq!(
        open.request.provenance.as_ref().unwrap().originating_fence,
        claim.lease.originating_fence()
    );
    let receipt = &open.response.as_ref().unwrap().as_ref().unwrap().receipt;
    assert_eq!(receipt.conversation_id.as_str(), proof.conversation_id);
    assert_eq!(ready.work.resolved_skills, Some(Vec::new()));
    assert_eq!(skills.calls.load(Ordering::Relaxed), 0);
}
