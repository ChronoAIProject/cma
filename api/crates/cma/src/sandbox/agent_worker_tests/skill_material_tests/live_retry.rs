use super::*;

const RETRY: Duration = Duration::from_secs(1);

pub(super) async fn exercise_live_skill_install_replays_pinned_material_after_lost_response() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::sandbox::AgentSkillInstallStatus;
    use layer2_core::{Authorization, Caller, Capability};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(uri).await.unwrap()).await;
    let harness = &fixture.harness;
    let original_skill = runtime_skill("7.0", 'a', "archive");
    let skills = ScriptedSkills::new([Ok(vec![original_skill.clone()])]);
    let admitted = harness.admit("live-skill", Vec::new()).await;
    fixture.run_startup(&admitted.id).await;
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let sandbox = harness
        .store
        .get_sandbox(&ready.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sandbox.runtime.unwrap().provision_generation, Some(2));
    assert_eq!(ready.conversation.runtime_generation, Some(1));
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    let authority = fixture.authority(&ready).await;
    let admitted_skill = authority
        .run(operations.install_skill(
            &caller,
            &ready.id,
            SkillRef {
                source: SkillSource::Ornn,
                id: SkillId::new("research"),
                version: Some("7.0".into()),
            },
        ))
        .await
        .expect("current Agent owner admits the skill request")
        .unwrap();
    let key = install_skill_key(&admitted_skill);
    harness.backend.record_install_skill_requests();
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    assert!(worker_with_skill_retry(&fixture, skills.clone(), RETRY)
        .run_one(&ready.id, SystemTime::now())
        .await
        .unwrap());
    let pending = harness.stored(&ready.id).await;
    assert_eq!(install_skill_key(&pending), key);
    assert_eq!(
        pending.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
    assert_eq!(
        pending.work.live_skills[0]
            .material
            .as_ref()
            .unwrap()
            .version,
        "7.0"
    );
    assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        snapshot.homes[&AgentSlot::new(ready.id.as_str())].skills,
        vec![original_skill.clone()]
    );

    let unavailable = ScriptedSkills::new([Err(AgentSkillResolutionError::Unavailable(
        "catalog down".into(),
    ))]);
    *unavailable.locators.lock().unwrap() =
        VecDeque::from([vec![original_skill.source_url.clone()]]);
    let worker = worker_with_skill_retry(&fixture, unavailable.clone(), RETRY);
    let target = Harness::target(&ready);
    let authority = fixture.authority(&ready).await;
    harness.registry.detach_owner(&authority.token);
    assert!(!harness.registry.published_target_is_attached(&target));
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(harness.registry.published_target_is_attached(&target));
    let resumed = harness.stored(&ready.id).await;
    assert_eq!(
        resumed.work.live_skills[0].status,
        AgentSkillInstallStatus::Pending
    );
    assert_eq!(install_skill_key(&resumed), key);
    assert_eq!(
        resumed.work.live_skills[0].material,
        pending.work.live_skills[0].material
    );
    assert_eq!(
        resumed.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    let retry_at = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&resumed.work.ready_at).unwrap());
    // Due selection compares the durable retry time with database time. Wait
    // past the whole retry second instead of passing a future worker clock.
    let due = retry_at + Duration::from_secs(1);
    if let Ok(wait) = due.duration_since(SystemTime::now()) {
        tokio::time::sleep(wait).await;
    }
    assert!(worker
        .run_one(&ready.id, retry_at.max(SystemTime::now()))
        .await
        .unwrap());
    let installed = harness.stored(&ready.id).await;
    let requests = harness.backend.install_skill_requests();
    assert_eq!(requests.len(), 2);
    assert!(requests.iter().all(|(runtime, request)| {
        runtime == &harness.runtime && request.request.rt_op_id == key.as_str()
    }));
    assert_eq!(requests[0].1.request.install, requests[1].1.request.install);
    assert!(installed.work.is_settled());
    assert_eq!(
        installed.work.live_skills[0].status,
        AgentSkillInstallStatus::Installed
    );
    assert_eq!(
        installed.work.live_skills[0].material,
        pending.work.live_skills[0].material
    );
    assert_eq!(installed.profile, ready.profile);
    assert_eq!(installed.work.resolved_skills, ready.work.resolved_skills);
    assert_eq!(installed.work.receipts, ready.work.receipts);
    assert_eq!(unavailable.calls.load(Ordering::Relaxed), 0);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(
        snapshot.homes[&AgentSlot::new(ready.id.as_str())].skills,
        vec![original_skill]
    );
    fixture.database.drop().await.unwrap();
}
