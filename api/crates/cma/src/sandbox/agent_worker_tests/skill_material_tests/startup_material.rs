use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn selected_material_survives_failure_stop_and_delete_without_resolution() {
    for rejected in [false, true] {
        let skills = ScriptedSkills::new([Ok(vec![runtime_skill("7.0", 'a', "archive")])]);
        let mut fixture = startup_fixture().await;
        let faults = MutationFaults::new(fixture.harness.adapter.clone());
        fixture.harness.adapter = faults.clone();
        let worker = worker_with_skills(&fixture, skills.clone());
        let harness = &fixture.harness;
        let agent = harness
            .admit(
                "material-cleanup",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: None,
                }],
            )
            .await;
        let terminal = if rejected {
            faults.refuse_open(AdapterError::Rejected("home was not created".into()));
            assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
            let failed = harness.stored(&agent.id).await;
            assert_eq!(failed.status, AgentStatus::Failed);
            failed
        } else {
            assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
            let ready = harness.stored(&agent.id).await;
            assert_eq!(ready.status, AgentStatus::Ready);
            harness
                .store
                .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
                    target: AgentControlTarget::from(&ready),
                    reason: AgentStopReason::Owner,
                    requested_at: rfc3339_at(SystemTime::now()),
                })
                .await
                .unwrap();
            assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
            let stopped = harness.stored(&agent.id).await;
            assert_eq!(stopped.status, AgentStatus::Stopped);
            assert_eq!(stopped.work.resolved_skills, ready.work.resolved_skills);
            stopped
        };
        assert_eq!(
            terminal.work.resolved_skills.as_ref().unwrap()[0].version,
            "7.0"
        );
        harness
            .store
            .schedule_agent_delete(AgentDeleteRequest {
                target: AgentControlTarget::from(&terminal),
                requested_at: rfc3339_at(SystemTime::now()),
            })
            .await
            .unwrap();
        assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
        let deleted = harness.stored(&agent.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.work.resolved_skills, terminal.work.resolved_skills);
        assert_eq!(deleted.profile, agent.profile);
        assert_eq!(skills.calls.load(Ordering::Relaxed), 1);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn restarted_home_reuses_material_when_alias_changes_or_metadata_disappears() {
    for unavailable in [false, true] {
        let first = runtime_skill("7.0", 'a', "original");
        let original = ScriptedSkills::new([Ok(vec![first.clone()])]);
        let mut fixture = startup_fixture().await;
        let faults = MutationFaults::new(fixture.harness.adapter.clone());
        fixture.harness.adapter = faults.clone();
        let worker = worker_with_skills(&fixture, original.clone());
        let harness = &fixture.harness;
        harness.backend.record_receiver_observations();
        let agent = harness
            .admit(
                "restart-material",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: Some("@stable".into()),
                }],
            )
            .await;
        faults.lose_open_receipt();
        assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
        let retrying = harness.stored(&agent.id).await;
        let initial = harness.backend.open_agent_complete_observations();
        assert_eq!(initial.len(), 1);
        assert!(retrying.conversation.conversation_id.is_none());
        assert_eq!(
            retrying.work.resolved_skills.as_ref().unwrap()[0].version,
            "7.0"
        );
        assert_eq!(original.calls.load(Ordering::Relaxed), 1);

        let result = if unavailable {
            Err(AgentSkillResolutionError::Unavailable(
                "metadata service is offline".into(),
            ))
        } else {
            Ok(vec![runtime_skill(
                "9.0",
                'b',
                "latest-now-points-elsewhere",
            )])
        };
        let replacement = ScriptedSkills::new([result]);
        *replacement.locators.lock().unwrap() =
            VecDeque::from([vec!["https://new-platform.example/current-download".into()]]);
        let worker = worker_with_skills(&fixture, replacement.clone());
        replay_startup(&worker, &retrying).await;
        let ready = harness.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.work.resolved_skills, retrying.work.resolved_skills);
        assert_eq!(ready.profile, agent.profile);
        assert_eq!(replacement.calls.load(Ordering::Relaxed), 0);
        let opens = harness.backend.open_agent_complete_observations();
        assert_eq!(opens.len(), 2);
        let first_open = &initial[0].request;
        let replay = &opens[1].request;
        assert_eq!(replay.request.rt_op_id, first_open.request.rt_op_id);
        assert_eq!(
            layer2_core::profiles::content_digest(&replay.request).unwrap(),
            layer2_core::profiles::content_digest(&first_open.request).unwrap()
        );
        assert_eq!(
            replay.provenance.as_ref().unwrap().originating_fence,
            first_open.provenance.as_ref().unwrap().originating_fence
        );
        let receipt = &opens[1]
            .response
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .receipt;
        assert_eq!(
            ready.conversation.conversation_id,
            Some(receipt.conversation_id.to_string())
        );
        let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
        assert_eq!(
            snapshot.homes[&AgentSlot::new(agent.id.to_string())].skills,
            [first]
        );
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn empty_skill_selection_is_committed_once_across_a_lost_reply_and_restart() {
    let original = ScriptedSkills::new([Ok(vec![])]);
    let mut fixture = startup_fixture().await;
    let faults = MutationFaults::new(fixture.harness.adapter.clone());
    fixture.harness.adapter = faults.clone();
    let worker = worker_with_skills(&fixture, original.clone());
    let harness = &fixture.harness;
    let agent = harness.admit("restart-empty", vec![]).await;
    assert_eq!(agent.work.resolved_skills, None);
    faults.lose_open_receipt();
    assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
    assert_eq!(
        harness.stored(&agent.id).await.work.resolved_skills,
        Some(vec![])
    );
    let replacement = ScriptedSkills::new([Err(AgentSkillResolutionError::Unavailable(
        "must not resolve".into(),
    ))]);
    replacement.locators.lock().unwrap().push_back(vec![]);
    let retrying = harness.stored(&agent.id).await;
    let worker = worker_with_skills(&fixture, replacement.clone());
    replay_startup(&worker, &retrying).await;
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.work.resolved_skills, Some(vec![]));
    assert_eq!(original.calls.load(Ordering::Relaxed), 1);
    assert_eq!(replacement.calls.load(Ordering::Relaxed), 0);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_home_evidence_without_material_fails_closed_before_resolution_or_effects() {
    for completed in [false, true] {
        let skills = ScriptedSkills::new([]);
        let fixture = startup_fixture().await;
        let worker = worker_with_skills(&fixture, skills.clone());
        let harness = &fixture.harness;
        let agent = harness.admit("legacy-home", vec![]).await;
        let mut legacy = harness.stored(&agent.id).await;
        let revision = legacy.revision;
        // Historical storage format for a split home effect with no skill material.
        let mut evidence = serde_json::json!({
            "step": "materialize_home",
            "operation_id": format!("agent:{}:home:create:v1", agent.id),
            "request_sha256": "c".repeat(64),
        });
        if completed {
            evidence["completed_at"] = serde_json::json!(rfc3339_at(harness.now));
            legacy
                .work
                .receipts
                .push(serde_json::from_value(evidence).unwrap());
        } else {
            legacy
                .work
                .cleanup_debt
                .push(serde_json::from_value(evidence).unwrap());
        }
        legacy.revision += 1;
        let updated = fixture.database.collection::<mongodb::bson::Document>("agents")
            .update_one(
                mongodb::bson::doc! {"_id": agent.id.as_str(), "revision": i64::try_from(revision).unwrap()},
                mongodb::bson::doc! {"$set": {
                    "revision": i64::try_from(legacy.revision).unwrap(),
                    "record.revision": i64::try_from(legacy.revision).unwrap(),
                    "record.work.receipts": mongodb::bson::serialize_to_bson(&legacy.work.receipts).unwrap(),
                    "record.work.cleanup_debt": mongodb::bson::serialize_to_bson(&legacy.work.cleanup_debt).unwrap(),
                }},
            )
            .await
            .unwrap();
        assert_eq!(updated.modified_count, 1);
        assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
        let failed = harness.stored(&agent.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().unwrap().class,
            "agent_skill_material_missing"
        );
        assert_eq!(failed.work.resolved_skills, None);
        assert_eq!(failed.work.cleanup_debt, legacy.work.cleanup_debt);
        assert_eq!(failed.work.receipts, legacy.work.receipts);
        assert_eq!(skills.calls.load(Ordering::Relaxed), 0);
        assert!(harness
            .backend
            .snapshot(&harness.runtime)
            .await
            .unwrap()
            .homes
            .is_empty());
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn invalid_resolved_material_and_runtime_locators_never_create_home_intent() {
    for case in 0..5 {
        let mut material = runtime_skill("7.0", 'a', "archive");
        match case {
            0 => material.id = "different".into(),
            1 => material.version = Some("@stable".into()),
            2 => material.archive_sha256 = "A".repeat(64),
            3 => material.source_url = "http://platform.example/archive".into(),
            _ => material.source_url = "https://user@platform.example/archive".into(),
        }
        let skills = ScriptedSkills::new([Ok(vec![material])]);
        let fixture = startup_fixture().await;
        let worker = worker_with_skills(&fixture, skills.clone());
        let harness = &fixture.harness;
        let agent = harness
            .admit(
                "invalid-material",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: None,
                }],
            )
            .await;
        assert!(worker.run_one(&agent.id, SystemTime::now()).await.unwrap());
        let failed = harness.stored(&agent.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        assert_eq!(
            failed.failure.as_ref().unwrap().class,
            "agent_skill_invalid"
        );
        assert_eq!(failed.work.resolved_skills, None);
        assert!(failed.work.cleanup_debt.is_empty());
        assert!(harness
            .backend
            .snapshot(&harness.runtime)
            .await
            .unwrap()
            .homes
            .is_empty());
        fixture.database.drop().await.unwrap();
    }
}
