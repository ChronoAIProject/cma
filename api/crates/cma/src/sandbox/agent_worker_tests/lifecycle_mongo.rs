use super::context_overlap_fixture::StartupPrompt;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn startup_write_readback_requires_exact_evidence_and_current_custody() {
    super::context_overlap_fixture::exercise_startup_write_readback().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_retry_pages_exclude_future_rows_within_the_same_second() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkDiscovery, AgentWorkerStore, StartupWorkFilter};
    use mongodb::bson::{doc, DateTime, Document};
    use std::collections::BTreeSet;
    use std::time::Duration;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let fixture = Fixture::new(client).await;
    let retry = fixture.admit("fractional-startup-retry", None).await;
    let peer = fixture.admit("whole-second-startup-peer", None).await;
    let agents = fixture.database.collection::<Document>("agents");
    let whole_second = "2020-01-01T00:00:00Z";
    let fractional = "2020-01-01T00:00:00.900Z";
    for (agent, ready_at) in [(&retry, fractional), (&peer, whole_second)] {
        let updated = agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {
                    "work_ready_at": ready_at,
                    "record.work.ready_at": ready_at,
                    "op_lease.lease_until_ms": 0_i64,
                }},
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
    }

    let bucket = layer2_core::sandbox_shard_id(retry.sandbox_id.as_str());
    let scope = WorkScope {
        member_instance_id: &fixture.coordinator.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 1,
    };
    let start = DateTime::parse_rfc3339_str(whole_second)
        .unwrap()
        .to_system_time();
    let holds = BTreeSet::new();
    let filter = AgentWorkDiscovery::new(&holds, StartupWorkFilter::All);
    let before = fixture
        .store()
        .due_in(&scope, start + Duration::from_millis(100), None, 1, filter)
        .await
        .unwrap();
    assert_eq!(before.candidates.len(), 1);
    assert_eq!(before.candidates[0].id, peer.id);
    assert!(before.next.is_none());

    let boundary = start + Duration::from_millis(900);
    let first = fixture
        .store()
        .due_in(&scope, boundary, None, 1, filter)
        .await
        .unwrap();
    let cursor = first
        .next
        .as_ref()
        .expect("both rows are due at the boundary");
    let second = fixture
        .store()
        .due_in(&scope, boundary, Some(cursor), 1, filter)
        .await
        .unwrap();
    assert_eq!(first.candidates.len(), 1);
    assert_eq!(second.candidates.len(), 1);
    assert_eq!(
        BTreeSet::from([
            first.candidates[0].id.clone(),
            second.candidates[0].id.clone()
        ]),
        BTreeSet::from([retry.id.clone(), peer.id.clone()]),
    );
    assert!(second.next.is_none());

    agents
        .update_one(
            doc! {"_id": retry.id.as_str()},
            doc! {"$set": {"work_ready_at": "2020-01-01T00:00:00.000junkZ"}},
        )
        .await
        .unwrap();
    let page = fixture
        .store()
        .due_in(&scope, boundary, None, 1, filter)
        .await
        .unwrap();
    assert_eq!(page.candidates.len(), 1);
    assert_eq!(page.candidates[0].id, peer.id);
    assert!(page.next.is_none());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_hold_keeps_expired_operations_visible_for_rollback() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::store::{AgentWorkDiscovery, AgentWorkerStore, StartupWorkFilter};
    use mongodb::bson::{doc, DateTime, Document};
    use std::collections::BTreeSet;
    use std::time::SystemTime;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = Fixture::new(mongodb::Client::with_uri_str(&uri).await.unwrap()).await;
    let agent = fixture.admit("held-startup", None).await;
    let scope = WorkScope {
        member_instance_id: &fixture.coordinator.instance_id,
        protocol: PROTOCOL_VERSION,
        buckets: &[layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())],
        placement_revision: 1,
    };
    let held_parents = BTreeSet::from([agent.sandbox_id.clone()]);
    let holds = BTreeSet::new();
    let exclude = AgentWorkDiscovery::new(&holds, StartupWorkFilter::Exclude(&held_parents));
    let probe = AgentWorkDiscovery::new(&holds, StartupWorkFilter::Probe(&agent.sandbox_id));
    let store = fixture.store();
    let before = store
        .due_in(&scope, SystemTime::now(), None, 1, exclude)
        .await
        .unwrap();
    assert!(before.candidates.is_empty());
    let directed = store
        .due_in(&scope, SystemTime::now(), None, 1, probe)
        .await
        .unwrap();
    assert_eq!(directed.candidates.len(), 1);
    assert_eq!(directed.candidates[0].id, agent.id);

    let expired = DateTime::now().timestamp_millis() - 1;
    let updated = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": agent.id.as_str()},
            doc! {"$set": {"op_lease.deadline_at_ms": expired}},
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    let after = store
        .due_in(&scope, SystemTime::now(), None, 1, exclude)
        .await
        .unwrap();
    assert_eq!(after.candidates.len(), 1);
    assert_eq!(after.candidates[0].id, agent.id);
    let directed = store
        .due_in(&scope, SystemTime::now(), None, 1, probe)
        .await
        .unwrap();
    assert!(directed.candidates.is_empty());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_failed_startup_settles_exact_custody_atomically() {
    for prompt in [
        StartupPrompt::Api,
        StartupPrompt::None,
        StartupPrompt::Trigger,
        StartupPrompt::Onboarding,
    ] {
        super::fixture_models::exercise_failed_startup(false, prompt).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_rollback_preserves_a_higher_fence_before_resume_and_after_proof() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use crate::sandbox::agent_worker::support::{
        effects::AgentOperationClaim,
        lifecycle_failure::{AgentStartupPersistence, AgentStartupWrites},
    };
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, FencedTimeoutGuard, Outcome, QuiescenceAuthority, QuiescenceEvidence,
        QuiescenceProof, QuiescenceTarget, RollbackCause,
    };
    use crate::store::agent_log_segments::startup_failure::{
        tests::configure_funding, MongoAgentStartupCustody,
    };
    use cma_operation_runner::fenced_timeout::TimeoutCustodyRefresh;
    use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::{AgentWorkerStore, SandboxStoreError};
    use mongodb::bson::{doc, Document};
    use std::sync::Arc;
    use std::time::SystemTime;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(&uri).await.unwrap();
    for before_resume in [true, false] {
        let fixture = Fixture::new(client.clone()).await;
        configure_funding(&fixture.database, &fixture.harness.workspace.owner).await;
        let agent = fixture
            .admit("startup-rollback-fence", Some("Hold this input"))
            .await;
        let command = fixture.command(&agent).await.unwrap();
        let authority = fixture.authority(&agent).await;
        let store = &fixture.harness.store;
        let agents = fixture.database.collection::<Document>("agents");
        let writes = AgentStartupWrites::new(
            client.clone(),
            agents.clone(),
            Arc::new(MongoAgentStartupCustody::new(store.clone())),
            store.agent_ownership.as_ref().unwrap().clone(),
        );
        let shard = layer2_core::sandbox_shard_id(agent.sandbox_id.as_str());
        let placement = WorkScope {
            member_instance_id: &authority.token.instance_id,
            protocol: PROTOCOL_VERSION,
            buckets: &[shard],
            placement_revision: 1,
        };
        let candidate = ScopedCandidate {
            id: agent.id.clone(),
            sandbox_id: agent.sandbox_id.clone(),
            shard_id: shard,
            placement_revision: 1,
        };
        authority
            .run(async {
                let mut claim = store
                    .claim_in(&placement, &candidate, SystemTime::now(), None)
                    .await
                    .map_err(|error| error.store_error)
                    .unwrap()
                    .unwrap();
                let current = || authority.is_current();
                let cause = RollbackCause::EffectRefused;
                let starting = AgentOperationClaim::from_startup(claim.clone()).unwrap();
                assert_eq!(
                    writes
                        .scope(&claim, &current)
                        .mark_fencing_rollback(&starting.context, Some(cause))
                        .await
                        .unwrap(),
                    Confirmed::Applied(cause)
                );
                claim.lease.phase = OpExecPhase::FencingRollback;
                let rollback = AgentOperationClaim::from_startup(claim.clone())
                    .unwrap()
                    .context;
                let initial_fence = i64::try_from(rollback.lease.op_fence).unwrap();
                let row = doc! {"_id": agent.id.as_str()};
                let advance_fence = async || {
                    let changed = agents
                        .update_one(
                            doc! {"_id": agent.id.as_str(), "op_lease.op_fence": initial_fence},
                            doc! {"$set": {"op_lease.op_fence": initial_fence + 1}},
                        )
                        .await
                        .unwrap();
                    assert_eq!(changed.modified_count, 1);
                };
                if before_resume {
                    advance_fence().await;
                }
                let scoped = writes.scope(&claim, &current);
                if !before_resume {
                    assert_eq!(
                        scoped.confirmed_rollback_lease(&rollback).await.unwrap(),
                        TimeoutCustodyRefresh::Current(rollback.lease.clone())
                    );
                    assert_eq!(
                        scoped.refresh_incarnation(&rollback).await.unwrap(),
                        Some(rollback.clone())
                    );
                }
                let clock = || mongodb::bson::DateTime::now().timestamp_millis();
                let outcome = FencedTimeoutGuard::new(scoped.as_ref(), &clock)
                    .run(
                        &rollback,
                        async { panic!("resumed rollback must skip Open") },
                        async |context| {
                            assert!(!before_resume, "a stale resume must stop before the effect");
                            let QuiescenceTarget::AgentSlot {
                                runtime_id,
                                boot_id,
                                slot,
                                authority_fence,
                            } = &context.quiescence_target
                            else {
                                panic!("expected an Agent target");
                            };
                            let proof = QuiescenceProof::confirm(
                                context,
                                QuiescenceEvidence::AgentSlot {
                                    authority: QuiescenceAuthority {
                                        action_key: context.quiescence_key().to_string(),
                                        runtime_generation: context.runtime_generation,
                                        owner_member: context.lease.owner_member.clone(),
                                        owner_epoch: context.owner_epoch,
                                    },
                                    runtime_id: runtime_id.clone(),
                                    boot_id: boot_id.clone(),
                                    slot: slot.clone(),
                                    authority_fence: *authority_fence + 1,
                                    surviving_processes: 0,
                                },
                            )
                            .expect("exact synthetic Purge observation");
                            advance_fence().await;
                            Ok(Some(proof))
                        },
                        async |()| panic!("resumed rollback must skip Ready publication"),
                        async |_, _| panic!("stale proof must not reach Failed publication"),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    outcome,
                    Outcome::StaleFence,
                    "before_resume={before_resume}"
                );
                assert!(matches!(
                    writes
                        .scope(&claim, &|| false)
                        .refresh_timeout_custody(&rollback)
                        .await
                        .unwrap(),
                    TimeoutCustodyRefresh::Missing
                ));
                assert_eq!(
                    scoped.confirmed_rollback_lease(&rollback).await.unwrap(),
                    TimeoutCustodyRefresh::StaleFence,
                );
                assert_eq!(
                    scoped.refresh_incarnation(&rollback).await,
                    Err(SandboxStoreError::Conflict),
                );
                let stored = agents.find_one(row).await.unwrap().unwrap();
                assert_eq!(stored.get_str("status").unwrap(), "starting");
                assert_eq!(
                    stored
                        .get_document("op_lease")
                        .unwrap()
                        .get_i64("op_fence")
                        .unwrap(),
                    initial_fence + 1
                );
                assert_eq!(
                    stored.get("op_rollback_cause"),
                    Some(&mongodb::bson::serialize_to_bson(&cause).unwrap())
                );
                assert_eq!(fixture.command(&agent).await.unwrap(), command);
            })
            .await
            .unwrap();
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3_failed_startup_replays_only_after_confirmed_readback() {
    for prompt in [StartupPrompt::Api, StartupPrompt::Onboarding] {
        super::fixture_models::exercise_failed_startup(true, prompt).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_sign_in_reaches_durable_reads_before_authentication_completes() {
    super::sign_in_tests::exercise_startup_sign_in(false, false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_sign_in_reaches_durable_reads_before_authentication_completes() {
    super::sign_in_tests::exercise_startup_sign_in(false, false, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    super::sign_in_tests::exercise_startup_sign_in(true, false, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_startup_timeout_preserves_visible_challenge_and_cleanup_intent() {
    super::sign_in_tests::exercise_startup_sign_in(true, true, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn first_prompt_attached_before_sign_in_notice_preserves_both_logs() {
    super::startup_publication_tests::first_prompt_attached_before_sign_in_notice_preserves_both_logs().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_reattachment_records_over_buffer_limit_admitted_output() {
    super::sign_in_tests::exercise_retained_output_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn settings_survive_reattachment_with_original_profile_and_open_receipt() {
    super::settings_replay_tests::exercise_settings_replay().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_open_complete_lost_reply_one_session() {
    super::settings_replay_tests::exercise_lost_open_reply().await;
}

pub(super) async fn assert_upgrade_uses_open_material(
    fixture: &super::first_message_contention_tests::scoped_startup::Fixture,
    ready: &super::Agent,
    reference: super::SkillRef,
    selected: &super::ResolvedAgentSkill,
) {
    use super::AgentOperationService;
    use layer2_core::profiles::SkillRef;
    use layer2_core::{Authorization, Caller, Capability};

    let harness = &fixture.harness;
    let caller = Caller::new(
        ready.owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let operations = AgentOperationService::new(harness.store.clone(), harness.registry.clone())
        .with_skill_upgrades_enabled(true);
    let authority = fixture.authority(ready).await;
    let upgrade = authority
        .run(operations.install_skill(
            &caller,
            &ready.id,
            SkillRef {
                version: Some("2.0".into()),
                ..reference
            },
        ))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        upgrade.work.live_skills.last().unwrap().previous.as_ref(),
        Some(selected)
    );
}

pub(super) fn assert_open_rejects_literal_mismatch(
    agent: &super::Agent,
    row: &mongodb::bson::Document,
    payload: &layer3_adapter::wire::v4::OpenAgentCompletePayload,
) {
    let mut mismatched = agent.clone();
    mismatched.profile.content.skills[0].version = Some("9.0".into());
    assert!(matches!(
        crate::store::startup_open::resolved_skills(row, &mismatched, payload, None),
        Err(
            layer2_core::sandbox::store::SandboxStoreError::InvalidTransaction(
                crate::store::startup_open::INVALID_SKILL_PIN
            )
        )
    ));
}

pub(super) fn assert_delayed_open_superseded(
    result: Result<
        Option<crate::sandbox::agent_worker::ScheduleOutcome>,
        crate::sandbox::lifecycle_failure::LifecycleTaskFailure,
    >,
) {
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use crate::sandbox::lifecycle_failure::{CauseClass, Origin, Phase};

    match result {
        Ok(Some(ScheduleOutcome::Idle)) => {}
        Err(failure) => {
            assert_eq!(failure.observation.phase, Phase::Execution);
            assert_eq!(failure.observation.origin, Origin::AuthorityScope);
            assert_eq!(failure.observation.cause_class, CauseClass::OwnershipStale);
        }
        unexpected => panic!("startup survived its winning Delete: {unexpected:?}"),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_delete_during_open_never_resurrects() {
    super::settings_replay_tests::exercise_delete_during_open().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_corrupt_attachment_does_not_starve_later_agents() {
    super::settings_replay_tests::exercise_corrupt_attachment().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c3_reconcile_replaces_unowned_recording_and_keeps_current_recording() {
    super::settings_replay_tests::exercise_unowned_recording().await;
}

pub(super) fn install_mongo_worker(
    fixture: &mut super::first_message_contention_tests::scoped_startup::Fixture,
    skills: std::sync::Arc<dyn super::AgentSkillResolver>,
) {
    use super::{
        AgentOperationService, AgentWorker, AgentWorkerConfig, AgentWorkerDependencies,
        DEPLOYMENT_ID,
    };
    use crate::sandbox::agent_worker::support::effects::ScopedAgentOperations;

    let store = fixture.harness.store.clone();
    let startup_writes = store.scoped_agent_startup_writes().unwrap();
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: fixture.harness.adapter.clone(),
            skills,
            registry: fixture.harness.registry.clone(),
            updates: fixture.harness.updates.clone(),
            operations: AgentOperationService::new(store.clone(), fixture.harness.registry.clone()),
        },
        AgentWorkerConfig::new(fixture.coordinator.instance_id.clone(), DEPLOYMENT_ID)
            .with_ownership(Some(fixture.coordinator.clone())),
    );
    worker
        .install_scoped_operations(
            ScopedAgentOperations {
                controls: worker.mongo_controls(store.clone()),
                connections: worker.scoped_connections(store.clone()),
            },
            startup_writes,
            layer3_adapter::codex::CodexConfig::default(),
        )
        .unwrap();
    fixture.harness.worker = worker;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_invalid_and_missing_skill_material_fail_before_open_intent() {
    use super::first_message_contention_tests::scoped_startup::Fixture;
    use super::settings_replay_tests::test_client;
    use super::skill_material_tests::runtime_skill;
    use super::{AgentStatus, ScriptedSkills, SkillId, SkillRef, SkillSource};
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::AgentCleanupDebt;
    use mongodb::bson::{doc, serialize_to_bson, Document};

    for legacy in [false, true] {
        let mut invalid = runtime_skill("7.0", 'a', "fixture");
        invalid.source_url = "http://skills.example/archive".into();
        let skills = ScriptedSkills::new(if legacy {
            vec![]
        } else {
            vec![Ok(vec![invalid])]
        });
        let mut fixture =
            Fixture::with_skills(test_client().await, false, false, skills.clone()).await;
        install_mongo_worker(&mut fixture, skills.clone());
        let harness = &fixture.harness;
        let admitted = harness
            .admit(
                "invalid-startup-material",
                vec![SkillRef {
                    source: SkillSource::Ornn,
                    id: SkillId::new("research"),
                    version: None,
                }],
            )
            .await;
        let agents = fixture.database.collection::<Document>("agents");
        let filter = doc! {"_id": admitted.id.as_str()};
        let mut retained = Vec::new();
        if legacy {
            retained.push(AgentCleanupDebt::materialize_home(
                "legacy-home".into(),
                "c".repeat(64),
            ));
            let update = agents
                .update_one(
                    filter.clone(),
                    doc! {"$set": {
                        "record.work.cleanup_debt": serialize_to_bson(&retained).unwrap(),
                        (crate::store::startup_open::RECORD_SKILLS): mongodb::bson::Bson::Null,
                    }},
                )
                .await
                .unwrap();
            assert_eq!(update.modified_count, 1);
        }

        assert_eq!(
            fixture.run_startup(&admitted.id).await,
            ScheduleOutcome::Completed
        );
        let failed = harness.stored(&admitted.id).await;
        assert_eq!(failed.status, AgentStatus::Failed);
        let expected = if legacy {
            "agent_skill_material_missing"
        } else {
            "agent_skill_invalid"
        };
        assert_eq!(failed.failure.unwrap().class, expected);
        assert!(failed.work.resolved_skills.is_none());
        assert_eq!(failed.work.cleanup_debt, retained);
        assert_eq!(
            skills.calls.load(std::sync::atomic::Ordering::Relaxed),
            usize::from(!legacy)
        );
        assert_eq!(fixture.open_calls(), 0);
        let row = agents.find_one(filter).await.unwrap().unwrap();
        let reservation = row
            .get_document("startup_failure_receipt")
            .unwrap()
            .get_document("reservation")
            .unwrap();
        assert_eq!(
            reservation.get("open_payload_sha256"),
            Some(&mongodb::bson::Bson::Null)
        );
        assert!(!reservation.contains_key(crate::store::startup_open::RESOLVED_SKILLS));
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
