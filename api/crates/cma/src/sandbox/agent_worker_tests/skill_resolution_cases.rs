use super::skill_material_tests::{
    replay_startup, startup_fixture, worker_with_skills, MutationFaults,
};
use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn transient_skill_resolution_retries_then_materializes_exact_archive() {
    let reference = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("research"),
        version: Some("7.0".into()),
    };
    let material = AgentSkill {
        id: "research".into(),
        name: None,
        version: Some("7.0".into()),
        archive_sha256: "e".repeat(64),
        source_url: "https://ornn.example/skills/research/7.0.tar.gz".into(),
    };
    let skills = ScriptedSkills::new([
        Err(AgentSkillResolutionError::Unavailable(
            "temporary outage".into(),
        )),
        Ok(vec![material.clone()]),
    ]);
    let fixture = startup_fixture().await;
    let harness = &fixture.harness;
    let worker = worker_with_skills(&fixture, skills.clone());
    harness.backend.record_receiver_observations();
    let agent = harness.admit("skills", vec![reference]).await;

    assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.status, AgentStatus::Starting);
    assert_eq!(retrying.work.attempts, 1);
    assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    assert!(retrying.work.resolved_skills.is_none());
    assert!(retrying.conversation.conversation_id.is_none());
    assert!(retrying.failure.is_none());
    assert!(harness
        .backend
        .open_agent_complete_observations()
        .is_empty());

    replay_startup(&worker, &retrying).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    let home = &snapshot.homes[&AgentSlot::new(agent.id.to_string())];
    assert_eq!(home.skills, [material]);
    assert_eq!(skills.calls.load(Ordering::Relaxed), 2);
    assert_eq!(
        ready.work.resolved_skills.as_ref().unwrap()[0].version,
        "7.0"
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_home_reply_retries_with_a_rotated_locator_for_the_same_archive() {
    let reference = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("research"),
        version: Some("@stable".into()),
    };
    let first = AgentSkill {
        id: "research".into(),
        name: None,
        version: Some("7.0".into()),
        archive_sha256: "e".repeat(64),
        source_url: "https://ornn.example/temporary/a.tar.gz".into(),
    };
    let second = AgentSkill {
        source_url: "https://ornn.example/temporary/b.tar.gz".into(),
        ..first.clone()
    };
    let skills = ScriptedSkills::new([Ok(vec![first.clone()]), Ok(vec![second])]);
    let mut fixture = startup_fixture().await;
    let faults = MutationFaults::new(fixture.harness.adapter.clone());
    fixture.harness.adapter = faults.clone();
    let harness = &fixture.harness;
    let worker = worker_with_skills(&fixture, skills.clone());
    harness.backend.record_receiver_observations();
    let agent = harness
        .admit("rotated-skill-locator", vec![reference])
        .await;

    faults.lose_open_receipt();
    assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.status, AgentStatus::Starting);
    assert_eq!(retrying.work.attempts, 1);
    assert!(retrying.conversation.conversation_id.is_none());
    let initial = harness.backend.open_agent_complete_observations();
    assert_eq!(initial.len(), 1);

    replay_startup(&worker, &retrying).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    assert!(ready.work.cleanup_debt.is_empty());
    assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    assert_eq!(ready.profile, agent.profile);
    assert_eq!(retrying.work.resolved_skills, ready.work.resolved_skills);
    let opens = harness.backend.open_agent_complete_observations();
    assert_eq!(opens.len(), 2);
    assert_eq!(opens[1].request.request, initial[0].request.request);
    assert_eq!(
        opens[1]
            .request
            .provenance
            .as_ref()
            .unwrap()
            .originating_fence,
        initial[0]
            .request
            .provenance
            .as_ref()
            .unwrap()
            .originating_fence
    );
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        snapshot.homes[&AgentSlot::new(agent.id.to_string())].skills,
        [first]
    );
    fixture.database.drop().await.unwrap();
}
