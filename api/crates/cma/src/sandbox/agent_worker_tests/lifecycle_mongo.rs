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
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn c3_failed_startup_replays_only_after_confirmed_readback() {
    super::fixture_models::exercise_failed_startup(true, StartupPrompt::Api).await;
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
        Err(layer2_core::sandbox::store::SandboxStoreError::Corrupt(_))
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
