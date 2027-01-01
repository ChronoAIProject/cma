use super::*;
use crate::sandbox::ownership_retry_hint::{AdvisoryDecision, OwnershipRetryHints};
use crate::store::agent_failure_pacing::ownership::FIELD as HINT;
use layer2_core::agent_ownership::{
    Authority, Member, OwnershipCoordinator, OwnershipStore, DEFAULT_MAX_OWNED_AGENTS,
};
use mongodb::bson::DateTime;

pub(super) fn member(id: &str) -> Member {
    Member {
        instance_id: id.into(),
        protocol: 1,
        relay_address: "http://fixture.invalid:8080".into(),
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
    }
}

/// The parent runtime binding the fixture receiver serves.
pub(super) fn retained_binding(handle: &str) -> layer2_core::sandbox::RuntimeBinding {
    layer2_core::sandbox::RuntimeBinding {
        runtime_id: handle.into(),
        boot_id: Some("a".repeat(32)),
        runtime_version: "image-v1".into(),
        provision_generation: Some(1),
        bound_at: NOW.into(),
    }
}

pub(super) async fn bind_runtime(
    store: &MongoSandboxStore,
    agent: &Agent,
    handle: &str,
) -> layer3_adapter::HomeVolumeAttachment {
    let mut parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let revision = parent.revision;
    parent.runtime = Some(retained_binding(handle));
    parent.lifecycle.runtime_generation_high_water = 1;
    let home = retained_home(&parent.id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.revision += 1;
    // Seed retained runtime state before enabling ownership; ordinary updates
    // deliberately cannot introduce a runtime binding outside lifecycle work.
    let fields = crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap();
    assert_eq!(
        store
            .sandboxes
            .update_one(
                doc! {"_id": parent.id.as_str(), "revision": revision as i64},
                doc! {"$set": fields}
            )
            .await
            .unwrap()
            .matched_count,
        1
    );
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    attachment
}

/// The bound Home the fixture receiver adopts.
pub(super) fn retained_home(id: &layer2_core::SandboxId) -> layer2_core::sandbox::SandboxHome {
    let mut home = layer2_core::sandbox::SandboxHome::reserve(
        id,
        layer3_adapter::HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture".into(),
            capacity_gib: 64,
            template_name: "fixture-seed".into(),
            template_generation: "generation-one".into(),
        },
    )
    .unwrap();
    home.bind(layer3_adapter::HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-home".into(),
        storage_generation: "original".into(),
    })
    .unwrap();
    home
}

pub(super) async fn fixture(
    suffix: &str,
) -> (
    Client,
    String,
    MongoSandboxStore,
    Agent,
    Arc<Authority>,
    Document,
) {
    let (client, name) = database(suffix).await;
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let mut agent = ready_conversation_fixture(&store, suffix).await;
    bind_runtime(&store, &agent, "runtime").await;
    // The surviving ordinary worker discovers admitted skill work on Ready Agents.
    use layer2_core::profiles::{SkillRef, SkillSource};
    use layer2_core::sandbox::agent_live_skills::AgentSkillAdmissionOrigin;
    use layer2_core::sandbox::AgentSkillInstallation;
    let mut skill = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: layer2_core::SkillId::new("fixture-retry-skill"),
        version: Some("1.0.0".into()),
    });
    skill.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: agent.work.next_fence,
    });
    agent.work.live_skills.push(skill);
    agent.revision += 1;
    replace_agent_fixture(&store, &agent).await;
    store = store
        .enable_agent_ownership("manager".into())
        .await
        .unwrap()
        .with_ownership_retry_hints(true);
    let manager = OwnershipCoordinator::register(
        store.agent_ownership.as_ref().unwrap().clone(),
        member("manager"),
    )
    .await
    .unwrap();
    let placement = store.fixture_agent_placement(&agent).await;
    let authority = manager.acquire_target(&placement).await.unwrap().unwrap();
    let hint = predecessor_hint(&store, &agent, authority.token.epoch).await;
    (client, name, store, agent, authority, hint)
}

/// Construct a retained predecessor BSON envelope for compatibility tests.
pub(super) async fn predecessor_hint(
    store: &MongoSandboxStore,
    agent: &Agent,
    epoch: u64,
) -> Document {
    let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let runtime = parent.runtime.unwrap();
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let now = DateTime::now();
    doc! {
        "version": 1_i64, "observation": uuid::Uuid::new_v4().to_string(),
        "reason": "capability_missing", "owner_protocol": 1_i64,
        "receiver_lease_ms": 10_000_i64, "retry_classifier_version": 1_i64,
        "observed_at": now, "until": DateTime::from_millis(now.timestamp_millis() + 60_000),
        "owner_epoch": i64::try_from(epoch).unwrap(), "claimed_revision": i64::try_from(agent.revision).unwrap(),
        "key": {
            "owner": agent.owner.as_str(), "sandbox": agent.sandbox_id.as_str(),
            "workspace": agent.workspace_id.as_str(), "worktree": agent.worktree_id.as_str(),
            "conversation": agent.conversation.conversation_id.as_deref().unwrap(),
            "generation": i64::try_from(agent.conversation.runtime_generation.unwrap()).unwrap(),
            "ready_at": &agent.work.ready_at, "attempts": i64::from(agent.work.attempts),
            "command_generation": row.get_i64("agent_command_admission_fence").unwrap_or(0),
            "runtime_id": runtime.runtime_id, "boot_id": runtime.boot_id,
            "runtime_version": runtime.runtime_version,
            "provision_generation": runtime.provision_generation.map(|value| i64::try_from(value).unwrap()),
            "bound_at": runtime.bound_at,
            "high_water": i64::try_from(parent.lifecycle.runtime_generation_high_water).unwrap(),
        },
    }
}

pub(super) async fn seed_predecessor_hint(
    store: &MongoSandboxStore,
    agent: &Agent,
    hint: &Document,
) {
    let written = store
        .agents
        .update_one(
            doc! {"_id": agent.id.as_str(), "revision": i64::try_from(agent.revision).unwrap()},
            doc! {"$set": {HINT: hint.clone()}},
        )
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    assert_eq!(read_hint(store, agent).await.as_ref(), Some(hint));
}

pub(super) async fn read_hint(store: &MongoSandboxStore, agent: &Agent) -> Option<Document> {
    store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .unwrap()
        .unwrap()
        .get_document(HINT)
        .ok()
        .cloned()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_survives_restart_and_epoch_change_without_sliding_deadline() {
    let (client, name, store, claimed, authority, observed) = fixture("retry_restart").await;
    seed_predecessor_hint(&store, &claimed, &observed).await;
    let before = store
        .agents
        .find_one(doc! {"_id": claimed.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(store.preflight(&claimed.id).await, AdvisoryDecision::Hold);
    assert_eq!(read_hint(&store, &claimed).await.as_ref(), Some(&observed));
    assert_eq!(
        store.get_agent(&claimed.id).await.unwrap().unwrap(),
        claimed
    );
    store
        .agent_ownership
        .as_ref()
        .unwrap()
        .release(&authority.token)
        .await
        .unwrap();
    drop(authority);
    let independent = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let mut restarted = MongoSandboxStore::open(&independent, &name)
        .await
        .unwrap()
        .enable_agent_ownership("successor".into())
        .await
        .unwrap()
        .with_ownership_retry_hints(true);
    assert_eq!(
        restarted.preflight(&claimed.id).await,
        AdvisoryDecision::Hold
    );
    assert_eq!(
        restarted
            .agents
            .find_one(doc! {"_id": claimed.id.as_str()})
            .await
            .unwrap()
            .unwrap()
            .get(HINT),
        before.get(HINT)
    );
    let until = *observed.get_datetime("until").unwrap();
    restarted.ownership_retry_hint_now = Some(until);
    assert_eq!(
        restarted.preflight(&claimed.id).await,
        AdvisoryDecision::Proceed
    );
    assert_eq!(
        read_hint(&restarted, &claimed).await.as_ref(),
        Some(&observed)
    );
    assert_eq!(
        restarted.get_agent(&claimed.id).await.unwrap(),
        Some(claimed)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_wakes_for_binding_admission_and_stop_but_not_bookkeeping() {
    let (client, name, store, agent, _, observed) = fixture("retry_wakes").await;
    seed_predecessor_hint(&store, &agent, &observed).await;
    for (field, value, holds) in [
        (
            "record.revision",
            Bson::Int64(agent.revision as i64 + 1),
            true,
        ),
        ("agent_command_admission_fence", Bson::Int64(1), false),
        (
            "record.requested_stop_reason",
            Bson::String("sandbox_retired".into()),
            false,
        ),
        ("record.work.attempts", Bson::Int32(1), false),
    ] {
        let original = store
            .agents
            .find_one(doc! {"_id": agent.id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let mut fields = doc! {field: value.clone()};
        if field == "record.revision" {
            fields.insert("revision", value);
        }
        store
            .agents
            .update_one(doc! {"_id": agent.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        assert_eq!(
            store.preflight(&agent.id).await,
            if holds {
                AdvisoryDecision::Hold
            } else {
                AdvisoryDecision::Proceed
            },
            "{field}"
        );
        store
            .agents
            .replace_one(doc! {"_id": agent.id.as_str()}, original)
            .await
            .unwrap();
    }
    for (field, value) in [
        ("record.runtime.boot_id", Bson::String("b".repeat(32))),
        (
            "record.runtime.runtime_version",
            Bson::String("replacement".into()),
        ),
        ("record.runtime.provision_generation", Bson::Int64(2)),
        (
            "record.runtime.bound_at",
            Bson::String("2026-09-06T00:00:00Z".into()),
        ),
        (
            "record.lifecycle.runtime_generation_high_water",
            Bson::Int64(2),
        ),
    ] {
        let original = store
            .sandboxes
            .find_one(doc! {"_id": agent.sandbox_id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let mut fields = doc! {field: value.clone()};
        if field == "record.runtime.runtime_version" {
            fields.insert("runtime_version", value);
        } else if field == "record.runtime.provision_generation" {
            fields.insert(
                "record.lifecycle.runtime_generation_high_water",
                value.clone(),
            );
            fields.insert("runtime_generation", value);
        }
        store
            .sandboxes
            .update_one(
                doc! {"_id": agent.sandbox_id.as_str()},
                doc! {"$set": fields},
            )
            .await
            .unwrap();
        assert!(store
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .is_some());
        assert_eq!(
            store.preflight(&agent.id).await,
            AdvisoryDecision::Proceed,
            "{field}"
        );
        store
            .sandboxes
            .replace_one(doc! {"_id": agent.sandbox_id.as_str()}, original)
            .await
            .unwrap();
    }
    let mut expired = store.clone();
    expired.ownership_retry_hint_now = Some(DateTime::from_millis(
        observed.get_datetime("until").unwrap().timestamp_millis(),
    ));
    assert_eq!(
        expired.preflight(&agent.id).await,
        AdvisoryDecision::Proceed
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_capture_rejects_later_agent_parent_and_owner_changes() {
    use layer2_core::agent_ownership::{OwnershipFailure, WorkScope};
    use layer2_core::sandbox::store::{AgentControlStore, AgentControlTarget, AgentStopRequest};
    use layer2_core::sandbox::AgentStopReason;
    use layer3_adapter::owner_protocol::OwnershipPhase;

    for changed in ["admission", "parent", "owner", "drain", "marker"] {
        let (client, name, store, agent, authority, _) =
            fixture(&format!("retry_stale_{changed}")).await;
        let store = store.with_agent_inspection_parking(true);
        let now = SystemTime::now();
        store
            .schedule_agent_stop(AgentStopRequest {
                target: AgentControlTarget::from(&agent),
                reason: AgentStopReason::Owner,
                requested_at: layer2_core::rfc3339_at(now),
            })
            .await
            .unwrap();
        let buckets = [layer2_core::sandbox_shard_id(agent.sandbox_id.as_str())];
        let scope = WorkScope {
            member_instance_id: &authority.token.instance_id,
            protocol: authority.token.protocol,
            buckets: &buckets,
            placement_revision: 1,
        };
        let due = store
            .due_scoped_agent_controls(&scope, now, 10, &Default::default())
            .await
            .unwrap();
        let [candidate] = due.as_slice() else {
            panic!("exact numbered Stop candidate");
        };
        assert_eq!(candidate.id, agent.id);
        let (claimed, parent, _, _, lease, status, epoch) = authority
            .run(store.claim_scoped_agent_control(&scope, candidate, now))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(status, AgentStatus::Stopping);
        assert_eq!(epoch, authority.token.epoch);
        let binding = parent.runtime.unwrap();

        match changed {
            "admission" => {
                store
                    .agents
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$inc": {"revision": 1_i64, "record.revision": 1_i64,
                        "agent_command_admission_fence": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "parent" => {
                store
                    .sandboxes
                    .update_one(
                        doc! {"_id": agent.sandbox_id.as_str()},
                        doc! {"$set": {"record.runtime.boot_id": "b".repeat(32)},
                        "$inc": {"revision": 1_i64, "record.revision": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            "owner" => {
                store
                    .agent_ownership
                    .as_ref()
                    .unwrap()
                    .release(&authority.token)
                    .await
                    .unwrap();
            }
            "drain" => {
                store
                    .agent_ownership
                    .as_ref()
                    .unwrap()
                    .heartbeat("manager", true)
                    .await
                    .unwrap();
            }
            "marker" => {
                store
                    .agents
                    .update_one(
                        doc! {"_id": agent.id.as_str()},
                        doc! {"$inc": {"op_lease.op_fence": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
            _ => unreachable!(),
        }
        let filter = doc! {"_id": agent.id.as_str()};
        let before = store
            .agents
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let failure = OwnershipFailure::http(OwnershipPhase::Challenge, 404);
        assert!(
            !store
                .park_agent_inspection(&authority.token, &claimed, &lease, &binding, failure,)
                .await
                .unwrap(),
            "{changed}"
        );
        let after = store.agents.find_one(filter).await.unwrap().unwrap();
        assert_eq!(after, before, "{changed}");
        assert!(!after.contains_key(HINT), "{changed}");
        assert!(
            !after.contains_key("runtime_inspection_park_v1"),
            "{changed}"
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_new_command_wakes_both_commit_orderings_and_replay_retains_hold() {
    use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::request;
    use cma_core_store::agent_command_store::AgentCommandStore;
    use layer2_core::sandbox::agent_io::CommandReservationResult;
    for hint_first in [false, true] {
        let (client, name, store, agent, authority, observed) = fixture("retry_command_race").await;
        let parent = store.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
        let mut command = request(&agent, &parent, "new-command");
        command.admitted_at = layer2_core::rfc3339_at(SystemTime::now());
        command.queue_deadline =
            layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(600));
        let candidate =
            layer2_core::sandbox::store::AgentConnectionRecoveryCandidate::from_agent(&agent)
                .unwrap();
        let now = SystemTime::now();
        let ConnectionRetryAdmission::Due(captured) = authority
            .run(store.admit_connection_retry(&candidate, now))
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("unheld retained connection");
        };
        if hint_first {
            seed_predecessor_hint(&store, &agent, &observed).await;
            assert_eq!(store.preflight(&agent.id).await, AdvisoryDecision::Hold);
            assert!(store
                .record_connection_retry(&captured, REFUSAL, now, Duration::from_secs(60))
                .await
                .unwrap());
        }
        assert!(matches!(
            store.reserve_command(command.clone()).await.unwrap(),
            CommandReservationResult::Created(_)
        ));
        assert!(!store
            .record_connection_retry(&captured, REFUSAL, now, Duration::from_secs(60))
            .await
            .unwrap());
        assert_eq!(store.preflight(&agent.id).await, AdvisoryDecision::Proceed);
        assert_eq!(
            read_hint(&store, &agent).await,
            hint_first.then(|| observed.clone())
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );

        let fresh = predecessor_hint(&store, &agent, authority.token.epoch).await;
        seed_predecessor_hint(&store, &agent, &fresh).await;
        let ConnectionRetryAdmission::Due(current) = authority
            .run(store.admit_connection_retry(&candidate, now))
            .await
            .unwrap()
            .unwrap()
        else {
            panic!("new command wakes the retained retry");
        };
        assert!(store
            .record_connection_retry(&current, REFUSAL, now, Duration::from_secs(60))
            .await
            .unwrap());
        let marker_before = marker(&store, &agent.id).await;
        assert!(matches!(
            store.reserve_command(command).await.unwrap(),
            CommandReservationResult::Existing(_)
        ));
        assert_eq!(store.preflight(&agent.id).await, AdvisoryDecision::Hold);
        assert!(matches!(
            store.admit_connection_retry(&candidate, now).await.unwrap(),
            ConnectionRetryAdmission::Held
        ));
        assert_eq!(read_hint(&store, &agent).await.as_ref(), Some(&fresh));
        assert_eq!(marker(&store, &agent.id).await, marker_before);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn ownership_retry_hint_expired_observation_never_renews_or_overwrites_newer_failure() {
    let (client, name, mut store, agent, authority, observed) =
        fixture("retry_fixed_interval").await;
    seed_predecessor_hint(&store, &agent, &observed).await;
    let until = *observed.get_datetime("until").unwrap();
    store.ownership_retry_hint_now = Some(until);
    assert_eq!(store.preflight(&agent.id).await, AdvisoryDecision::Proceed);
    assert_eq!(read_hint(&store, &agent).await.as_ref(), Some(&observed));

    // The surviving retained-retry publisher also refuses a stale captured
    // observation after a newer refusal has been recorded.
    let captured = authority
        .run(observation(&store, &agent.id, 0))
        .await
        .unwrap();
    assert!(store
        .record_connection_retry(&captured, REFUSAL, time(0), Duration::from_secs(60))
        .await
        .unwrap());
    assert!(!store
        .record_connection_retry(&captured, REFUSAL, time(60), Duration::from_secs(60))
        .await
        .unwrap());
    let fresh = authority
        .run(observation(&store, &agent.id, 60))
        .await
        .unwrap();
    assert!(store
        .record_connection_retry(&fresh, REFUSAL, time(60), Duration::from_secs(60))
        .await
        .unwrap());
    let expected = marker(&store, &agent.id).await;
    assert_eq!(expected.get_str("until").unwrap(), stamp(180));
    assert!(!store
        .record_connection_retry(&captured, REFUSAL, time(60), Duration::from_secs(60))
        .await
        .unwrap());
    assert!(!store
        .record_connection_retry(&fresh, REFUSAL, time(60), Duration::from_secs(60))
        .await
        .unwrap());
    assert_eq!(marker(&store, &agent.id).await, expected);
    assert_eq!(read_hint(&store, &agent).await.as_ref(), Some(&observed));
    assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(agent));
    client.database(&name).drop().await.unwrap();
}
