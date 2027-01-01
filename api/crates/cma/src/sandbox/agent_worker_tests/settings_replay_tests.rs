use crate::sandbox::live_agents::AttachVerifiedRuntime;
use super::first_message_contention_tests::scoped_startup::Fixture;
use super::*;
use crate::sandbox::agent_worker::ScheduleOutcome;
use layer2_core::sandbox::AgentSettings;
use layer2_core::{Authorization, Caller, Capability};
use mongodb::bson::{doc, Document};
use mongodb::Client;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn pending_settings_recover_after_lost_reply_and_accept_the_next_message() {
    let mut fixture = Fixture::new(test_client().await).await;
    install_mongo_worker(&mut fixture);
    let harness = &fixture.harness;
    let admitted = harness.admit("settings-lost-reply", Vec::new()).await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&admitted.id).await;
    let target = Harness::target(&ready);
    let authority = fixture.authority(&ready).await;
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let desired = AgentSettings {
        model: "gpt-6".into(),
        reasoning_effort: ThinkingEffort::XHigh,
        permission_mode: PermissionLevel::Guarded,
        system_prompt: None,
    };
    let service = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    let interrupted = ConversationInputSender::spawn(1, |input| async move {
        assert!(matches!(input, ConversationInput::Configure { .. }));
        Err(AdapterError::Unavailable("confirmation lost".into()))
    });
    let (_updates, receive) = mpsc::channel(1);
    authority
        .run(async {
            let witness = harness
                .store
                .read_runtime_attachment(&authority.token, None)
                .await
                .unwrap()
                .unwrap();
            harness
                .registry
                .attach_verified_runtime(
                    &witness,
                    interrupted.clone(),
                    receive,
                    harness.updates.clone(),
                )
                .unwrap();
            let result = service
                .update_settings(&caller, &ready.id, desired.clone())
                .await;
            assert!(
                matches!(
                    result,
                    Err(layer2_core::sandbox::AgentOperationError::DeliveryAmbiguous { .. })
                ),
                "{result:?}"
            );
        })
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while harness.registry.published_attachment(&target).is_some() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("interrupted settings writer remains published");
    let pending = harness.stored(&ready.id).await;
    assert!(pending.settings_pending());
    assert_eq!(pending.settings(), desired);
    assert_eq!(fixture.reconcile_connections().await, 1);
    let recovered = harness.stored(&ready.id).await;
    assert_eq!(Harness::target(&recovered), target);
    assert_eq!(recovered.settings(), desired);
    assert!(!recovered.settings_pending());
    assert_eq!(
        recovered.conversation.last_seq,
        pending.conversation.last_seq + 1
    );
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert_eq!(harness.stored(&ready.id).await, recovered);
    authority
        .run(async {
            let runtime = AgentRuntimeTarget {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.runtime_generation,
            };
            assert_eq!(
                harness
                    .registry
                    .reconnect_settings_writer(&runtime, &interrupted)
                    .await,
                Err(AgentRuntimeError::StaleGeneration),
            );
            assert!(harness.registry.resolve(&target).is_some());
            service
                .send_message(&caller, &ready.id, "after recovery".into())
                .await
                .unwrap();
        })
        .await
        .unwrap();
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_settings_replay() {
    let mut fixture = Fixture::new(test_client().await).await;
    install_mongo_worker(&mut fixture);
    let harness = &fixture.harness;
    let admitted = harness.admit("settings-replay", Vec::new()).await;
    assert_eq!(
        fixture.run_startup(&admitted.id).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&admitted.id).await;
    assert_eq!(ready.work.resolved_skills.as_deref(), Some([].as_slice()));
    assert_eq!(ready.status, AgentStatus::Ready);
    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": ready.id.as_str()};
    let initial_record = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let attachment = initial_record
        .get_document("startup_ready_receipt")
        .expect("Ready preserves the original Open evidence");
    let settings = AgentSettings {
        model: "gpt-6".into(),
        reasoning_effort: ThinkingEffort::XHigh,
        permission_mode: layer2_core::profiles::PermissionLevel::Guarded,
        system_prompt: None,
    };
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone());
    let authority = fixture.authority(&ready).await;
    authority
        .run(operations.update_settings(&caller, &ready.id, settings.clone()))
        .await
        .unwrap()
        .unwrap();
    let target = Harness::target(&ready);
    assert!(harness.registry.resolve(&target).is_some());
    harness.registry.detach_owner(&authority.token);
    assert!(harness.registry.resolve(&target).is_none());
    assert_eq!(fixture.reconcile_connections().await, 1);
    let recovered = harness.stored(&ready.id).await;
    assert!(recovered.operation_lease().is_none());
    assert_eq!(recovered.status, AgentStatus::Ready);
    assert_eq!(recovered.settings(), settings);
    assert_eq!(recovered.profile, ready.profile);
    assert_eq!(
        recovered.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        recovered.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );
    let recovered_record = agents.find_one(filter).await.unwrap().unwrap();
    assert_eq!(
        recovered_record
            .get_document("startup_ready_receipt")
            .unwrap(),
        attachment
    );
    assert!(harness.registry.resolve(&target).is_some());
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_corrupt_attachment() {
    let fixture = Fixture::new(test_client().await).await;
    let harness = &fixture.harness;
    let mut agents = [
        harness.admit("attachment-one", Vec::new()).await,
        harness.admit("attachment-two", Vec::new()).await,
    ];
    // Scoped connection discovery scans by ascending Agent ID.
    agents.sort_by(|left, right| left.id.cmp(&right.id));
    for agent in &mut agents {
        assert_eq!(
            fixture.run_startup(&agent.id).await,
            ScheduleOutcome::Completed
        );
        *agent = harness.stored(&agent.id).await;
        assert_eq!(agent.status, AgentStatus::Ready);
        let authority = fixture.authority(agent).await;
        harness.registry.detach_owner(&authority.token);
        assert!(harness.registry.resolve(&Harness::target(agent)).is_none());
    }
    let [corrupt, healthy] = agents;
    let rows = fixture.database.collection::<Document>("agents");
    let before = rows
        .find_one(doc! {"_id": corrupt.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(before.contains_key("runtime_attachment"));
    assert_eq!(
        rows.update_one(
            doc! {"_id": corrupt.id.as_str()},
            doc! {"$set": {"runtime_attachment": "invalid attachment evidence"}},
        )
        .await
        .unwrap()
        .modified_count,
        1
    );

    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(harness
        .registry
        .resolve(&Harness::target(&corrupt))
        .is_none());
    assert!(harness
        .registry
        .resolve(&Harness::target(&healthy))
        .is_some());
    assert_eq!(harness.stored(&corrupt.id).await, corrupt);
    assert_eq!(harness.stored(&healthy.id).await, healthy);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn test_client() -> Client {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("C3 requires a disposable MongoDB replica set");
    Client::with_uri_str(&uri).await.unwrap()
}

pub(super) async fn exercise_lost_open_reply() {
    use super::skill_material_tests::runtime_skill;
    use crate::store::startup_open::RESOLVED_SKILLS;
    use layer2_core::sandbox::SandboxEventKind;
    use layer3_adapter::wire::v4::{MutationProvenance, OpenAgentCompletePayload};

    let mut selected = runtime_skill("1.0", 'a', "original");
    selected.name = Some("Research".into());
    let skills = ScriptedSkills::new([Ok(vec![selected.clone()])]);
    let fixture = Fixture::with_skills(test_client().await, false, false, skills.clone()).await;
    let harness = &fixture.harness;
    let reference = SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new(&selected.id),
        version: Some("@stable".into()),
    };
    let agent = harness
        .admit("open-reply-loss", vec![reference.clone()])
        .await;
    assert!(agent.work.resolved_skills.is_none());
    let lease = fixture.admitted_lease(&agent.id).await;
    let key = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    assert_eq!(
        fixture.run_startup(&agent.id).await,
        ScheduleOutcome::Completed
    );
    assert_eq!(
        harness.stored(&agent.id).await.status,
        AgentStatus::Starting
    );
    let retry = fixture.admitted_lease(&agent.id).await;
    assert_eq!(retry.deadline_at_ms, lease.deadline_at_ms);
    assert_eq!(
        retry.effect_keys(agent.id.as_str()),
        lease.effect_keys(agent.id.as_str())
    );

    let agents = fixture.database.collection::<Document>("agents");
    let filter = doc! {"_id": agent.id.as_str()};
    let pending = agents.find_one(filter.clone()).await.unwrap().unwrap();
    let selected_material = vec![ResolvedAgentSkill {
        source: reference.source,
        id: reference.id.clone(),
        name: selected.name,
        version: selected.version.unwrap(),
        archive_sha256: selected.archive_sha256,
    }];
    assert_eq!(
        &pending[RESOLVED_SKILLS],
        &mongodb::bson::serialize_to_bson(&selected_material).unwrap()
    );
    assert_eq!(
        harness
            .stored(&agent.id)
            .await
            .work
            .resolved_skills
            .as_ref(),
        Some(&selected_material)
    );
    let pinned: OpenAgentCompletePayload = mongodb::bson::deserialize_from_document(
        pending
            .get_document("startup_open_payload")
            .unwrap()
            .clone(),
    )
    .unwrap();
    assert_eq!(pinned.rt_op_id, key.as_str());
    super::lifecycle_mongo::assert_open_rejects_literal_mismatch(&agent, &pending, &pinned);
    let digest = layer2_core::profiles::content_digest(&pinned).unwrap();
    let pinned_provenance = pending.get_document("startup_open_provenance").unwrap();
    let provenance: MutationProvenance =
        mongodb::bson::deserialize_from_document(pinned_provenance.clone()).unwrap();
    assert_eq!(provenance.originating_fence, lease.originating_fence());
    assert_eq!(
        provenance.workspace_id.as_deref(),
        Some(agent.workspace_id.as_str())
    );
    let ready_at =
        mongodb::bson::DateTime::parse_rfc3339_str(pending.get_str("work_ready_at").unwrap())
            .unwrap()
            .timestamp_millis();
    assert!(retry.lease_until_ms <= ready_at && ready_at <= lease.deadline_at_ms);

    let first = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(first.agents.len(), 1);
    assert_eq!(first.worktrees.len(), 1);
    // The receiver only drops this reply on a physical execution. Replaying
    // the effect must still publish from its original retained receipt.
    harness
        .backend
        .lose_next_lifecycle_response(&harness.runtime, key.as_str());
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            fixture.coordinator.maintain().await.unwrap();
            if fixture.run_startup_if_due(&agent.id).await == Some(ScheduleOutcome::Completed) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the original Open must reach its admitted retry");
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation.runtime_generation, Some(1));
    assert_eq!(
        ready.work.resolved_skills.as_ref(),
        Some(&selected_material)
    );
    assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
    let persisted = agents.find_one(filter).await.unwrap().unwrap();
    let receipt = persisted.get_document("startup_ready_receipt").unwrap();
    assert_eq!(receipt.get_str("open_request_sha256").unwrap(), digest);
    assert_eq!(
        receipt.get_document("open_provenance").unwrap(),
        pinned_provenance
    );
    assert!(!persisted.contains_key("startup_open_payload"));
    assert!(!persisted.contains_key("startup_open_provenance"));
    assert!(!persisted.contains_key(RESOLVED_SKILLS));

    let calls = harness.backend.open_agent_complete_observations();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].request.request, pinned);
    assert_eq!(calls[1].request.request, pinned);
    assert!(calls[0].response.as_ref().unwrap().is_err());
    assert!(calls[1].response.as_ref().unwrap().is_ok());

    let native = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert_eq!(native.agents, first.agents);
    assert_eq!(native.worktrees, first.worktrees);
    let tree = harness
        .store
        .get_worktree(&ready.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Ready);
    assert_eq!(tree.branch, first.worktrees.values().next().unwrap().branch);
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        first.agents.values().next().map(|id| id.0.as_ref())
    );
    let logs = harness.store.agent_log(&ready.id, 0, 32).await.unwrap();
    assert_eq!(
        logs.iter()
            .filter(|entry| matches!(
                entry.kind,
                AgentLogKind::StatusChanged {
                    to: AgentStatus::Ready,
                    ..
                }
            ))
            .count(),
        1
    );
    let events = harness
        .store
        .sandbox_events(&ready.sandbox_id, 0, 32)
        .await
        .unwrap();
    let expected = SandboxEventKind::AgentStatusChanged {
        agent_id: ready.id.clone(),
        from: AgentStatus::Starting,
        to: AgentStatus::Ready,
    };
    assert_eq!(
        events.iter().filter(|event| event.kind == expected).count(),
        1
    );
    assert!(harness.registry.resolve(&Harness::target(&ready)).is_some());
    super::lifecycle_mongo::assert_upgrade_uses_open_material(
        &fixture,
        &ready,
        reference,
        &selected_material[0],
    )
    .await;
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_unowned_recording() {
    let mut fixture = Fixture::new(test_client().await).await;
    let unowned = fixture.harness.admit("unowned-recording", Vec::new()).await;
    let current = fixture.harness.admit("current-recording", Vec::new()).await;
    for agent in [&unowned, &current] {
        assert_eq!(
            fixture.run_startup(&agent.id).await,
            ScheduleOutcome::Completed
        );
    }
    let unowned = fixture.harness.stored(&unowned.id).await;
    let current = fixture.harness.stored(&current.id).await;
    assert_eq!(unowned.status, AgentStatus::Ready);
    assert_eq!(current.status, AgentStatus::Ready);
    let unowned_target = Harness::target(&unowned);
    let current_target = Harness::target(&current);
    let unowned_owner = fixture.authority(&unowned).await;
    let current_owner = fixture.authority(&current).await;
    let registry = Arc::new(LiveAgentRegistry::default());
    let unowned_fence = fixture
        .harness
        .registry
        .published_attachment(&unowned_target)
        .unwrap()
        .identity()
        .authority_fence;
    let current_fence = fixture
        .harness
        .registry
        .published_attachment(&current_target)
        .unwrap()
        .identity()
        .authority_fence;
    let (unowned_input, unowned_output, _unowned_updates) = channels();
    let orphan = registry
        .attach(
            unowned.id.clone(),
            unowned_target.conversation_id.clone(),
            unowned_target.runtime_generation,
            unowned_fence,
            unowned.capabilities.clone(),
            unowned_input,
            unowned_output,
            Arc::new(NoopRecorder),
        )
        .unwrap();
    registry.publish_and_activate(&orphan).unwrap();
    registry.install_ownership(fixture.coordinator.clone());

    let (current_input, current_output, _current_updates) = channels();
    let retained = current_owner
        .run(async {
            let attachment = registry
                .attach(
                    current.id.clone(),
                    current_target.conversation_id.clone(),
                    current_target.runtime_generation,
                    current_fence,
                    current.capabilities.clone(),
                    current_input,
                    current_output,
                    Arc::new(NoopRecorder),
                )
                .unwrap();
            registry.publish_and_activate(&attachment).unwrap();
            attachment.identity()
        })
        .await
        .unwrap();
    assert!(registry.target_is_attached(&unowned_target));
    assert!(!registry.owned_target_is_recording(&unowned_target, &unowned_owner.token));
    assert!(registry.owned_target_is_recording(&current_target, &current_owner.token));
    fixture.harness.registry.detach_owner(&unowned_owner.token);
    fixture.harness.registry.detach_owner(&current_owner.token);
    fixture.harness.registry = registry.clone();
    install_mongo_worker(&mut fixture);

    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(registry.owned_target_is_recording(&unowned_target, &unowned_owner.token));
    assert!(registry.owned_target_is_recording(&current_target, &current_owner.token));
    assert_eq!(
        registry
            .published_attachment(&current_target)
            .unwrap()
            .identity(),
        retained
    );
    fixture.database.drop().await.unwrap();
}

pub(super) fn install_mongo_worker(fixture: &mut Fixture) {
    super::lifecycle_mongo::install_mongo_worker(fixture, Arc::new(EmptyAgentSkillResolver));
}

pub(super) async fn exercise_delete_during_open() {
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::AgentControlResult;

    let mut fixture = Fixture::new(test_client().await).await;
    install_mongo_worker(&mut fixture);
    let harness = &fixture.harness;
    let agent = harness.admit("delete-during-open", Vec::new()).await;
    let startup = fixture.admitted_lease(&agent.id).await;
    let key = startup
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = harness
        .backend
        .pause_open_agent_complete_reply(&harness.runtime, key.as_str());
    tokio::time::timeout(Duration::from_secs(15), async {
        let opening = fixture.try_run_startup_if_due(&agent.id);
        tokio::pin!(opening);
        tokio::select! {
            result = &mut opening => panic!("startup completed before its reply was released: {result:?}"),
            settled = settled => settled.expect("the receiver must commit Open"),
        }
        let opened = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert_eq!(opened.agents.len(), 1);
        assert_eq!(opened.worktrees.len(), 1);
        let current = harness.stored(&agent.id).await;
        assert_eq!(current.status, AgentStatus::Starting);
        assert!(matches!(
            harness.store.schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&current),
                requested_at: rfc3339_at(SystemTime::now()),
            }).await.unwrap(),
            AgentControlResult::Scheduled(agent) if agent.status == AgentStatus::Deleting
        ));
        let delete = fixture.admitted_lease(&agent.id).await;
        assert_eq!(delete.op_kind, MajorOpKind::DeleteAgent);
        assert!(delete.op_fence > startup.op_fence);
        assert_eq!(fixture.run_startup(&agent.id).await, ScheduleOutcome::Completed);
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        release.send(()).expect("the Open reply must remain held");
        super::lifecycle_mongo::assert_delayed_open_superseded(opening.await);
        assert_eq!(harness.stored(&agent.id).await, deleted);
    })
    .await
    .expect("Delete must settle before the delayed Open reply is received");

    let deleted = harness.stored(&agent.id).await;
    assert!(deleted.conversation.conversation_id.is_none());
    let row = fixture
        .database
        .collection::<Document>("agents")
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(row.contains_key("agent_delete_finality"));
    assert!(!row.contains_key("startup_ready_receipt"));
    let tree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Removed);
    let native = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(native.agents.is_empty());
    assert!(native.worktrees.is_empty());
    fixture.database.drop().await.unwrap();
}
