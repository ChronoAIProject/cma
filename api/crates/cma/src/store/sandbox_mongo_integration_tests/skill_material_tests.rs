use super::*;
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope, PROTOCOL_VERSION};
use layer2_core::profiles::{SkillRef, SkillSource};
use layer2_core::sandbox::{AgentCleanupDebt, ResolvedAgentSkill};
use layer2_core::SkillId;

use super::super::agents::{agent_document, read_agent};

fn selected_material() -> Vec<ResolvedAgentSkill> {
    vec![ResolvedAgentSkill {
        source: SkillSource::Ornn,
        id: SkillId::new("research"),
        name: None,
        version: "7.0".into(),
        archive_sha256: "a".repeat(64),
    }]
}

fn select_reference(agent: &mut Agent) {
    agent.profile.content.skills = vec![SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("research"),
        version: Some("@stable".into()),
    }];
}

#[test]
fn bson_skill_material_roundtrip_preserves_absence_empty_and_literal_selection() {
    let mut agent = agent_for_worker("agt_material_bson", NOW);
    let document = agent_document(&agent).unwrap();
    assert!(!document
        .get_document("record")
        .unwrap()
        .get_document("work")
        .unwrap()
        .contains_key("resolved_skills"));
    assert_eq!(read_agent(&document).unwrap(), agent);
    agent.work.resolved_skills = Some(vec![]);
    assert_eq!(read_agent(&agent_document(&agent).unwrap()).unwrap(), agent);
    select_reference(&mut agent);
    let profile = agent.profile.clone();
    agent.work.resolved_skills = Some(selected_material());
    let document = agent_document(&agent).unwrap();
    let stored = read_agent(&document).unwrap();
    assert_eq!(stored, agent);
    assert_eq!(stored.profile, profile);
    let material = document
        .get_document("record")
        .unwrap()
        .get_document("work")
        .unwrap()
        .get_array("resolved_skills")
        .unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(material.len(), 4);
    assert_eq!(material.get_str("version").unwrap(), "7.0");
    assert!(material.get("source_url").is_none());
}

#[test]
fn bson_skill_material_rejects_corruption_and_injected_locator_fields() {
    let mut agent = agent_for_worker("agt_material_corrupt", NOW);
    select_reference(&mut agent);
    agent.work.resolved_skills = Some(selected_material());
    for case in 0..6 {
        let mut document = agent_document(&agent).unwrap();
        let work = document
            .get_document_mut("record")
            .unwrap()
            .get_document_mut("work")
            .unwrap();
        if case == 0 {
            work.insert("resolved_skills", Vec::<Bson>::new());
        } else {
            let item = work.get_array_mut("resolved_skills").unwrap()[0]
                .as_document_mut()
                .unwrap();
            match case {
                1 => {
                    item.insert("id", "different");
                }
                2 => {
                    item.insert("version", "");
                }
                3 => {
                    item.insert("archive_sha256", "A".repeat(64));
                }
                4 => {
                    item.insert("source_url", "https://platform.example/archive");
                }
                _ => {
                    item.insert("bearer", "forbidden-authority-field");
                }
            }
        }
        assert!(matches!(
            read_agent(&document),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    agent.work.resolved_skills.as_mut().unwrap()[0].id = SkillId::new("different");
    assert!(matches!(
        agent_document(&agent),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

fn startup_mutation(current: &Agent, at: &str) -> AgentWorkMutation {
    let lease = current.operation_lease().unwrap();
    let mut next = current.clone();
    next.updated_at = at.into();
    next.revision += 1;
    AgentWorkMutation {
        expected_agent_revision: current.revision,
        holder: lease.owner_member.clone(),
        fence: lease.op_fence,
        agent: next,
        worktree: None,
        appended_at: at.into(),
        sandbox_event: None,
        agent_logs: vec![],
    }
}

fn open_intent(current: &Agent, at: &str) -> AgentWorkMutation {
    let lease = current.operation_lease().unwrap();
    let operation_id = lease
        .effect_keys(current.id.as_str())
        .supervisor_operation_key("open_agent_complete")
        .to_string();
    let mut mutation = startup_mutation(current, at);
    mutation
        .agent
        .work
        .cleanup_debt
        .push(AgentCleanupDebt::open(operation_id, "c".repeat(64)));
    mutation
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn mongo_skill_material_is_atomic_fenced_and_immutable_for_ordinary_saves() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_skill_material_{}", std::process::id());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    for empty in [false, true] {
        let suffix = if empty { "empty" } else { "selected" };
        let (_, _, mut stale) = claimed_agent_work_fixture(&store, suffix).await;
        if !empty {
            select_reference(&mut stale);
        }
        replace_agent_fixture(&store, &stale).await;
        let material = if empty { vec![] } else { selected_material() };
        let mut ordinary = stale.clone();
        ordinary.revision += 1;
        ordinary.work.resolved_skills = Some(material.clone());
        assert_eq!(
            store.save_agent(stale.revision, ordinary).await,
            Err(SandboxStoreError::Conflict)
        );
        let expired = store.agents.update_one(
            doc! {"_id": stale.id.as_str(), "op_lease.op_fence": i64::try_from(stale.operation_fence()).unwrap()},
            doc! {"$set": {"op_lease.lease_until_ms": 0_i64}},
        ).await.unwrap();
        assert_eq!(expired.matched_count, 1);
        let candidate = ScopedCandidate {
            id: stale.id.clone(),
            sandbox_id: stale.sandbox_id.clone(),
            shard_id: layer2_core::sandbox_shard_id(stale.sandbox_id.as_str()),
            placement_revision: 1,
        };
        let buckets = [candidate.shard_id];
        let scope = WorkScope {
            member_instance_id: "worker-b",
            protocol: PROTOCOL_VERSION,
            buckets: &buckets,
            placement_revision: candidate.placement_revision,
        };
        let now = std::time::SystemTime::now();
        let at = layer2_core::rfc3339_at(now);
        let current = store
            .claim_in(&scope, &candidate, now, None)
            .await
            .map_err(|error| error.store_error)
            .unwrap()
            .unwrap()
            .agent;
        assert_eq!(current.operation_fence(), stale.operation_fence() + 1);
        let mut stale_pin = startup_mutation(&stale, &at);
        stale_pin.agent.work.resolved_skills = Some(material.clone());
        assert_eq!(
            store.commit_agent_work(stale_pin).await,
            Err(SandboxStoreError::Conflict)
        );
        let mut pin = startup_mutation(&current, &at);
        pin.agent.work.resolved_skills = Some(material);
        store.commit_agent_work(pin.clone()).await.unwrap();
        let current = store.get_agent(&current.id).await.unwrap().unwrap();
        assert_eq!(current, pin.agent);
        assert!(current.work.cleanup_debt.is_empty());
        let accepted = open_intent(&current, &at);
        for missing_material in [false, true] {
            let mut half = accepted.clone();
            if missing_material {
                half.agent.work.resolved_skills = None;
            } else {
                half.agent.work.cleanup_debt.clear();
            }
            assert_eq!(
                store.commit_agent_work(half).await,
                Err(SandboxStoreError::Conflict)
            );
            assert_eq!(
                store.get_agent(&stale.id).await.unwrap(),
                Some(current.clone())
            );
        }
        store.commit_agent_work(accepted.clone()).await.unwrap();
        let stored = store.get_agent(&stale.id).await.unwrap().unwrap();
        assert_eq!(stored, accepted.agent);
        assert_eq!(stored.profile, stale.profile);
        for case in 0..4 {
            if empty && case == 1 {
                continue;
            }
            let mut changed = stored.clone();
            changed.revision += 1;
            match case {
                0 => changed.work.resolved_skills = None,
                1 => changed.work.resolved_skills.as_mut().unwrap()[0].version = "9.0".into(),
                2 => changed.owner = SubjectId::new("different-owner"),
                _ => changed.profile.digest = "e".repeat(64),
            }
            assert_eq!(
                store.save_agent(stored.revision, changed).await,
                Err(SandboxStoreError::Conflict)
            );
        }
        let mut unchanged = stored.clone();
        unchanged.revision += 1;
        store
            .save_agent(stored.revision, unchanged.clone())
            .await
            .unwrap();
        assert_eq!(store.get_agent(&stale.id).await.unwrap(), Some(unchanged));
    }
    client.database(&name).drop().await.unwrap();
}

#[path = "skill_upgrade_tests.rs"]
mod upgrade_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn scoped_skill_claim_checks_shard_holds_and_pending_origin() {
    use std::collections::BTreeSet;
    use std::time::{Duration, SystemTime};

    use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
    use layer2_core::sandbox::{
        agent_live_skills::AgentSkillAdmissionOrigin, AgentSkillInstallation, AgentWorkState,
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set is required");
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_scoped_skill_{}", std::process::id());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let parent = sandbox("skill-parent");
    store.create_sandbox(parent.clone()).await.unwrap();

    let bucket = layer2_core::sandbox_shard_id(parent.id.as_str());
    let foreign = (0..)
        .map(|index| SandboxId(format!("foreign-skill-{index}")))
        .find(|id| layer2_core::sandbox_shard_id(id.as_str()) != bucket)
        .unwrap();
    let mut skill = AgentSkillInstallation::new(SkillRef {
        source: SkillSource::Ornn,
        id: SkillId::new("research"),
        version: Some("1.0.0".into()),
    });
    skill.origin = Some(AgentSkillAdmissionOrigin {
        operation_id: "install-skill:1".into(),
        originating_fence: 1,
    });
    let ready = |id, parent_id: SandboxId| {
        let mut agent = agent_for_worker(id, NOW);
        agent.sandbox_id = parent_id;
        agent.status = AgentStatus::Ready;
        agent.work = AgentWorkState::settled(NOW.into());
        agent.work.live_skills.push(skill.clone());
        agent
    };
    let held = ready("agt_held_skill", parent.id.clone());
    let eligible = ready("agt_ready_skill", parent.id.clone());
    for agent in [
        ready("agt_foreign_skill", foreign),
        held.clone(),
        eligible.clone(),
    ] {
        store
            .agents
            .insert_one(agent_document(&agent).unwrap())
            .await
            .unwrap();
    }
    let scope = WorkScope {
        member_instance_id: "skill-manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[bucket],
        placement_revision: 2,
    };
    let now = SystemTime::now();
    let duration = Duration::from_secs(30);
    let mut candidates = store
        .due_skills_in(&scope, now, 1, &BTreeSet::from([held.id.clone()]))
        .await
        .unwrap();
    assert_eq!(candidates.len(), 1);
    let candidate = candidates.pop().unwrap();
    assert_eq!(candidate.id, eligible.id);
    let mut stale = candidate.clone();
    stale.placement_revision -= 1;
    assert!(store
        .claim_skill_in(&scope, &stale, now, duration)
        .await
        .unwrap()
        .is_none());

    let (one, two) = tokio::join!(
        store.claim_skill_in(&scope, &candidate, now, duration),
        store.claim_skill_in(&scope, &candidate, now, duration),
    );
    let claimed: Vec<_> = [one.unwrap(), two.unwrap()].into_iter().flatten().collect();
    let [claimed] = claimed.as_slice() else {
        panic!("expected one guarded claim")
    };
    assert_eq!(claimed.revision, eligible.revision + 1);
    assert_eq!(claimed.work.pending_skill(), Some(&skill));
    assert!(claimed.operation_lease().is_none());
    assert!(claimed
        .work
        .owns(scope.member_instance_id, eligible.work.next_fence));
    assert_eq!(
        store.get_agent(&eligible.id).await.unwrap().as_ref(),
        Some(claimed)
    );

    store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": {"retirement_seal": {}}},
        )
        .await
        .unwrap();
    let held_candidate = store
        .due_skills_in(&scope, now, 1, &BTreeSet::new())
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(held_candidate.id, held.id);
    assert!(store
        .claim_skill_in(&scope, &held_candidate, now, duration)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store.get_agent(&held.id).await.unwrap().as_ref(),
        Some(&held)
    );

    client.database(&name).drop().await.unwrap();
}
