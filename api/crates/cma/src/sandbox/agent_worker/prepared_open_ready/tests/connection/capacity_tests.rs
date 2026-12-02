use super::*;
use crate::store::native_prepared::tests::open_ready_fixture::adoption_policy;
use layer2_core::sandbox::store::AgentLogStore;
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind};
use mongodb::bson::{doc, serialize_to_bson, Document};

mod adoption_races;
mod review_tests;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_settles_capacity_under_its_new_claim() {
    let fixture = Fixture::new().await;
    assert!(fixture.publish().await.unwrap());
    let mut full = fixture
        .store
        .get_agent(&fixture.agent.id)
        .await
        .unwrap()
        .unwrap();
    let revision = full.revision;
    full.conversation.first_message = Some(
        FirstMessageRecord::new(&full.creation_key, "retained input", rfc3339_at(at())).unwrap(),
    );
    full.revision += 1;
    fixture
        .store
        .save_agent(revision, full.clone())
        .await
        .unwrap();
    fill_count_boundary(&fixture.client.database(&fixture.name), &full).await;

    let result = finish_connection(&fixture).await;
    // Eventless retained connection replay uses no additional history capacity.
    assert_eq!(result, Ok(()));
    let completed = current(&fixture).await;
    assert_eq!(completed.conversation.last_seq, 10_000);
    assert_eq!(
        completed.conversation.first_message,
        full.conversation.first_message
    );
    assert!(completed.work.lease.is_none());
    fixture.cleanup().await;
}

async fn fill_count_boundary(database: &mongodb::Database, full: &Agent) {
    let entries: Vec<_> = (full.conversation.last_seq + 1..=10_000)
        .map(|seq| {
            let entry = AgentLogEntry {
                agent_id: full.id.clone(),
                seq,
                appended_at: full.updated_at.clone(),
                kind: retained_connection_completion(),
            };
            doc! {"_id":format!("{}:{seq:020}", full.id), "document_schema_version":1_i64,
            "agent_id":full.id.as_str(), "seq":seq as i64, "record":serialize_to_bson(&entry).unwrap()}
        })
        .collect();
    database
        .collection::<Document>("agent_log")
        .insert_many(entries)
        .await
        .unwrap();
    let result = database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id":full.id.as_str(), "revision":full.revision as i64},
            doc! {"$set":{"last_seq":10_000_i64, "record.conversation.last_seq":10_000_i64}},
        )
        .await
        .unwrap();
    assert_eq!(result.matched_count, 1);
}

fn retained_connection_completion() -> AgentLogKind {
    AgentLogKind::Historical {
        payload: serde_json::json!({
            "type": "work_step_completed",
            "step": "publish_connection",
        }),
        preparation_failure: None,
    }
}

async fn current(fixture: &Fixture) -> Agent {
    fixture
        .store
        .get_agent(&fixture.agent.id)
        .await
        .unwrap()
        .unwrap()
}

async fn initialize_connection(fixture: &Fixture) -> Agent {
    assert!(fixture.publish().await.unwrap());
    let mut full = current(fixture).await;
    let revision = full.revision;
    full.conversation.first_message = Some(
        FirstMessageRecord::new(&full.creation_key, "retained input", rfc3339_at(at())).unwrap(),
    );
    full.revision += 1;
    fixture
        .store
        .save_agent(revision, full.clone())
        .await
        .unwrap();
    fill_count_boundary(&fixture.client.database(&fixture.name), &full).await;
    current(fixture).await
}

fn connection_proposal(claimed: &Agent, now: SystemTime) -> AgentWorkMutation {
    let lease = claimed.work.lease.as_ref().unwrap();
    let at = rfc3339_at(now);
    let mut next = claimed.clone();
    assert!(next.work.owns(&lease.holder, lease.fence));
    next.work.settle(at.clone());
    next.revision += 1;
    next.updated_at.clone_from(&at);
    AgentWorkMutation {
        expected_agent_revision: claimed.revision,
        holder: lease.holder.clone(),
        fence: lease.fence,
        appended_at: at,
        agent: next,
        agent_logs: Vec::new(),
        worktree: None,
        sandbox_event: None,
    }
}

async fn finish_connection(fixture: &Fixture) -> Result<(), SandboxStoreError> {
    use layer2_core::sandbox::store::WorktreeStore;
    let now = SystemTime::now();
    let claimed = fixture
        .store
        .claim_agent_work(
            &fixture.agent.id,
            "open-worker",
            rfc3339_at(now),
            rfc3339_at(now + std::time::Duration::from_secs(120)),
        )
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    let mut parents = fixture.context.publication_parents();
    parents.worktree_revision = fixture
        .store
        .get_worktree(&claimed.worktree_id)
        .await?
        .ok_or(SandboxStoreError::NotFound)?
        .revision;
    fixture
        .store
        .commit_agent_connection_work(connection_proposal(&claimed, now), parents)
        .await
}

async fn stage_retained_ready(fixture: &Fixture) -> Agent {
    let claimed = &fixture.agent;
    let lease = claimed.work.lease.as_ref().unwrap();
    let stamp = rfc3339_at(at());
    let mut next = claimed.clone();
    let debt = next.work.cleanup_debt.pop().unwrap();
    next.work
        .receipts
        .push(layer2_core::sandbox::AgentWorkReceipt {
            effect: debt.effect,
            operation_id: debt.operation_id,
            request_sha256: debt.request_sha256,
            completed_at: stamp.clone(),
        });
    next.conversation.conversation_id = next.work.warm_conversation_id.clone();
    next.conversation.runtime_generation = Some(1);
    assert!(next.work.owns(&lease.holder, lease.fence));
    next.work.settle(stamp.clone());
    next.hydrate_operation_lease(claimed.operation_lease().cloned());
    next.revision += 1;
    next.updated_at.clone_from(&stamp);
    fixture
        .store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision: claimed.revision,
            holder: lease.holder.clone(),
            fence: lease.fence,
            appended_at: stamp,
            agent: next,
            worktree: None,
            sandbox_event: None,
            agent_logs: Vec::new(),
        })
        .await
        .unwrap();
    current(fixture).await
}

async fn initialize_ready(fixture: &Fixture) -> Agent {
    let mut staged = stage_retained_ready(fixture).await;
    let revision = staged.revision;
    staged.conversation.first_message = Some(
        FirstMessageRecord::new(&staged.creation_key, "retained input", rfc3339_at(at())).unwrap(),
    );
    staged.revision += 1;
    fixture
        .store
        .save_agent(revision, staged.clone())
        .await
        .unwrap();
    fill_count_boundary(&fixture.client.database(&fixture.name), &staged).await;
    current(fixture).await
}

fn ready_proposal(fixture: &Fixture, claimed: &Agent, now: SystemTime) -> AgentWorkMutation {
    retained_ready_proposal(claimed, &fixture.context.worktree, &rfc3339_at(now))
}

async fn finish_ready(fixture: &Fixture) -> Result<(), SandboxStoreError> {
    let now = SystemTime::now();
    let claimed = fixture
        .store
        .claim_agent_work(
            &fixture.agent.id,
            "open-worker",
            rfc3339_at(now),
            rfc3339_at(now + std::time::Duration::from_secs(300)),
        )
        .await?
        .ok_or(SandboxStoreError::Conflict)?;
    fixture
        .store
        .commit_agent_connection_work(
            ready_proposal(fixture, &claimed, now),
            fixture.context.publication_parents(),
        )
        .await
}

async fn assert_capacity_refused(fixture: &Fixture, before: &Agent) {
    let observed = current(fixture).await;
    assert_eq!(observed.status, AgentStatus::Starting);
    assert_eq!(observed.conversation, before.conversation);
    assert_eq!(observed.work.receipts, before.work.receipts);
    assert_eq!(observed.work.cleanup_debt, before.work.cleanup_debt);
}

async fn preserved_prefix(fixture: &Fixture, through: i64) -> Vec<Document> {
    use futures_util::TryStreamExt;
    fixture
        .client
        .database(&fixture.name)
        .collection::<Document>("agent_log")
        .find(doc! {"agent_id": fixture.agent.id.as_str(), "seq": {"$lte": through}})
        .sort(doc! {"seq": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap()
}

async fn check_publication(fixture: &Fixture, previous: &Agent, batch: i64) -> Agent {
    let through = previous.conversation.last_seq as i64;
    let published = current(fixture).await;
    assert_eq!(published.conversation.last_seq as i64, through + batch);
    assert_eq!(
        published.conversation.conversation_id,
        previous.conversation.conversation_id
    );
    assert_eq!(
        published.conversation.runtime_generation,
        previous.conversation.runtime_generation
    );
    assert_eq!(published.work.receipts, previous.work.receipts);
    assert_eq!(
        published.conversation.first_message,
        previous.conversation.first_message
    );
    assert!(published.work.lease.is_none());
    let database = fixture.client.database(&fixture.name);
    let seal = database
        .collection::<Document>("agent_log_segments")
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(seal.get_i64("start_seq").unwrap(), 1);
    assert_eq!(seal.get_i64("end_seq").unwrap(), through);
    let head = database
        .collection::<Document>("agent_log_heads")
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(head.get_i64("active_ordinal").unwrap(), 1);
    assert_eq!(head.get_i64("active_start_seq").unwrap(), through + 1);
    assert_eq!(head.get_i64("active_count").unwrap(), batch);
    let publication = database
        .collection::<Document>("agent_log_publications")
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    let key = publication.get_str("publication_key").unwrap();
    assert!(key.starts_with("pending-worker:v1:"));
    let admission = database
        .collection::<Document>("agent_log_admissions")
        .find_one(doc! {"publication_key": key})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(admission.get_str("kind").unwrap(), "activation");
    assert_eq!(
        admission.get("recovery_gate"),
        Some(&mongodb::bson::Bson::Null)
    );
    assert_eq!(admission.get("fingerprint"), publication.get("fingerprint"));
    assert_eq!(publication.get_i64("first_seq").unwrap(), through + 1);
    assert_eq!(publication.get_i64("last_seq").unwrap(), through + batch);
    let log = preserved_prefix(fixture, through + batch).await;
    let kinds: Vec<_> = log[through as usize..]
        .iter()
        .map(|row| {
            mongodb::bson::deserialize_from_bson::<AgentLogEntry>(
                row.get("record").unwrap().clone(),
            )
            .unwrap()
            .kind
        })
        .collect();
    assert_eq!(
        kinds,
        [
            AgentLogKind::ConversationOpened {
                conversation_id: published.conversation.conversation_id.clone().unwrap(),
                runtime_generation: published.conversation.runtime_generation.unwrap(),
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Starting,
                to: AgentStatus::Ready
            },
        ]
    );
    assert_eq!(
        fixture
            .client
            .database(&fixture.name)
            .collection::<Document>("agent_commands")
            .count_documents(doc! { "agent_id": fixture.agent.id.as_str() })
            .await
            .unwrap(),
        0
    );
    let compatible = MongoSandboxStore::open(&fixture.client, &fixture.name)
        .await
        .unwrap();
    assert_eq!(
        compatible.get_agent(&published.id).await.unwrap().as_ref(),
        Some(&published)
    );
    let page = compatible
        .agent_log(&published.id, through as u64 - 1, (batch + 1) as u16)
        .await
        .unwrap();
    assert_eq!(page.first().unwrap().seq, through as u64);
    assert_eq!(page.last().unwrap().seq, published.conversation.last_seq);
    published
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn selected_full_legacy_connection_publishes_the_original_step() {
    let fixture = Fixture::with_adoption(None, true).await;
    let full = initialize_connection(&fixture).await;
    adoption_policy(&fixture.client, &fixture.name, full.id.as_str(), 0, true).await;
    let prefix = preserved_prefix(&fixture, 10_000).await;
    finish_connection(&fixture).await.unwrap();
    let done = current(&fixture).await;
    assert_eq!(done.conversation, full.conversation);
    assert!(done.work.lease.is_none());
    assert_eq!(
        done.conversation.first_message.as_ref().unwrap().state,
        layer2_core::sandbox::FirstMessageDelivery::Queued
    );
    assert!(done.operation_lease().is_none());
    assert_eq!(preserved_prefix(&fixture, 10_000).await, prefix);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn selected_full_legacy_ready_publishes_existing_open_receipt() {
    let fixture = Fixture::with_adoption(None, true).await;
    let full = initialize_ready(&fixture).await;
    adoption_policy(&fixture.client, &fixture.name, full.id.as_str(), 0, true).await;
    let prefix = preserved_prefix(&fixture, 10_000).await;
    let original_open = full.work.receipts.last().unwrap();
    assert_eq!(
        original_open.effect,
        layer2_core::sandbox::AgentEffect::OpenConversation
    );
    assert_eq!(full.status, AgentStatus::Starting);

    finish_ready(&fixture).await.unwrap();

    let ready = check_publication(&fixture, &full, 2).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.work.receipts.last(), Some(original_open));
    assert_eq!(
        ready.conversation.first_message,
        full.conversation.first_message
    );
    assert_eq!(preserved_prefix(&fixture, 10_000).await, prefix);
    fixture.cleanup().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn selected_connection_crosses_the_byte_budget_below_the_row_limit() {
    let fixture = Fixture::with_adoption(None, true).await;
    let staged = stage_retained_ready(&fixture).await;
    let full = crate::store::fill_agent_capacity_to_fixture(
        &fixture.store,
        staged,
        None,
        Some(64 * 1024 * 1024 - 1),
    )
    .await;
    assert!(full.conversation.last_seq < 10_000);
    adoption_policy(&fixture.client, &fixture.name, full.id.as_str(), 0, true).await;
    finish_ready(&fixture).await.unwrap();
    check_publication(&fixture, &full, 2).await;
    fixture.cleanup().await;
}
