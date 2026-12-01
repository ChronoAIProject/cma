use super::*;

#[tokio::test]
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
    let (harness, placement, _) = Harness::with_scoped_startup(skills.clone()).await;
    harness.backend.record_receiver_observations();
    let agent = harness.admit("skills", vec![reference]).await;
    placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());

    harness.run(&agent.id, harness.now).await;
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

    let retry_at = harness.now + Duration::from_secs(2);
    assert!(harness.worker.run_one(&agent.id, retry_at).await.unwrap());
    assert!(!harness.worker.run_one(&agent.id, retry_at).await.unwrap());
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
}

#[tokio::test]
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
    let (mut harness, placement, coordinator) = Harness::with_scoped_startup(skills.clone()).await;
    harness.backend.record_receiver_observations();
    let faults = super::skill_material_tests::attach_scoped_mutation_faults(
        &mut harness,
        skills.clone(),
        coordinator,
    );
    let agent = harness
        .admit("rotated-skill-locator", vec![reference])
        .await;
    placement.set_parent(agent.id.clone(), agent.sandbox_id.clone());

    faults.lose_open_receipt();
    harness.run(&agent.id, harness.now).await;
    let retrying = harness.stored(&agent.id).await;
    assert_eq!(retrying.status, AgentStatus::Starting);
    assert_eq!(retrying.work.attempts, 1);
    assert!(retrying.conversation.conversation_id.is_none());
    let initial = harness.backend.open_agent_complete_observations();
    assert_eq!(initial.len(), 1);

    let retry_at = harness.now + Duration::from_secs(2);
    assert!(harness.worker.run_one(&agent.id, retry_at).await.unwrap());
    assert!(!harness.worker.run_one(&agent.id, retry_at).await.unwrap());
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
}
