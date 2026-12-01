use super::*;

use layer2_core::sandbox::store::SandboxStoreError;

pub(super) mod aborted;

type CommitTrace = Arc<Mutex<Vec<(mongodb::bson::Document, i64)>>>;

struct ReadbackPause {
    agent_id: AgentId,
    fence: i64,
    ready_transaction: Option<(mongodb::bson::Document, i64)>,
    entered: tokio::sync::oneshot::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

fn writes_ready_receipt(command: &mongodb::bson::Document, pause: &ReadbackPause) -> bool {
    command.get_str("update").ok() == Some("agents")
        && command.get_str("comment").ok() == Some("lifecycle.transition")
        && command.get_array("updates").is_ok_and(|updates| {
            updates
                .iter()
                .filter_map(mongodb::bson::Bson::as_document)
                .any(|update| {
                    update.get_document("q").is_ok_and(|query| {
                        query.get_str("_id").ok() == Some(pause.agent_id.as_str())
                            && query.get_i64("op_lease.op_fence").ok() == Some(pause.fence)
                    }) && update
                        .get_document("u")
                        .and_then(|mutation| mutation.get_document("$set"))
                        .is_ok_and(|fields| {
                            fields.contains_key("startup_ready_receipt.sandbox_event")
                        })
                })
        })
}

async fn wait_for_majority_ready(database: &mongodb::Database, agent_id: &AgentId) {
    use mongodb::bson::{doc, Document};
    use mongodb::options::ReadConcern;

    let agents = database.collection::<Document>("agents");
    let filter = doc! {
        "_id": agent_id.as_str(),
        "status": "ready",
        "startup_ready_receipt.sandbox_event": {"$exists": true},
    };
    while agents
        .find_one(filter.clone())
        .read_concern(ReadConcern::majority())
        .await
        .unwrap()
        .is_none()
    {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

mod notice;
pub(super) use notice::first_prompt_attached_before_sign_in_notice_preserves_both_logs;

async fn claimed_startup(harness: &Harness) -> (Agent, Sandbox) {
    let admitted = harness.admit("publication-fence", vec![]).await;
    let current = harness
        .store
        .claim_agent_work(
            &admitted.id,
            "agent-worker",
            rfc3339_at(harness.now),
            rfc3339_at(harness.now + Duration::from_secs(30)),
        )
        .await
        .unwrap()
        .unwrap();
    let parent = harness
        .store
        .get_sandbox(&current.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    (current, parent)
}

pub(super) async fn completed_open_cannot_publish_after_parent_or_lease_custody_changes() {
    use super::first_message_contention_tests::scoped_startup;
    use mongodb::bson::{doc, Document};
    use mongodb::Client;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    for change in [
        "parent-retire",
        "parent-pause",
        "runtime",
        "holder",
        "fence",
        "expiry",
    ] {
        let fixture = scoped_startup::Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
        let agent = fixture
            .harness
            .admit_with_first_message(
                "stale-open-witness",
                Vec::new(),
                Some("Retain original input"),
            )
            .await;
        let command = fixture.command(&agent).await.unwrap();
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let (settled, release) = fixture
            .harness
            .backend
            .pause_open_agent_complete_reply(&fixture.harness.runtime, key.as_str());
        tokio::time::timeout(Duration::from_secs(10), async {
            let startup = fixture.try_run_startup_if_due(&agent.id);
            tokio::pin!(startup);
            tokio::select! {
                settled = settled => settled.expect("native Open must complete"),
                finished = &mut startup => panic!("startup returned before Open reply: {finished:?}"),
            }
            // Simulate a competing write at the persistence boundary while the
            // exact Open receipt is held off the wire.
            let (collection, filter, changes) = match change {
                "parent-retire" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"status": "retiring", "record.status": "retiring"},
                ),
                "parent-pause" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"status": "pausing", "record.status": "pausing"},
                ),
                "runtime" => (
                    "sandboxes",
                    doc! {"_id": agent.sandbox_id.as_str()},
                    doc! {"record.runtime.runtime_id": "replacement-runtime"},
                ),
                "holder" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.owner_member": "successor-manager"},
                ),
                "fence" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.op_fence": i64::try_from(lease.op_fence + 1).unwrap()},
                ),
                "expiry" => (
                    "agents",
                    doc! {"_id": agent.id.as_str(), "op_lease.op_id": &lease.op_id},
                    doc! {"op_lease.lease_until_ms": 0_i64},
                ),
                _ => unreachable!(),
            };
            assert_eq!(
                fixture
                    .database
                    .collection::<Document>(collection)
                    .update_one(filter, doc! {"$set": changes})
                    .await
                    .unwrap()
                    .matched_count,
                1
            );
            release.send(()).unwrap();
            let result = startup.await;
            assert!(
                !matches!(result, Ok(Some(super::super::agent_worker::ScheduleOutcome::Completed))),
                "{change}: stale Open published Ready"
            );
        }).await.expect("bounded startup guard");
        let stored = fixture.harness.stored(&agent.id).await;
        assert_eq!(stored.status, AgentStatus::Starting, "{change}");
        assert!(stored.conversation.conversation_id.is_none(), "{change}");
        assert_eq!(fixture.command(&agent).await.unwrap(), command, "{change}");
        assert!(fixture.wake.is_empty(), "{change}");
        assert!(
            fixture.harness.backend.prompt_acceptances().is_empty(),
            "{change}"
        );
        assert_eq!(
            fixture
                .harness
                .backend
                .snapshot(&fixture.harness.runtime)
                .await
                .unwrap()
                .agents
                .len(),
            1,
            "{change}"
        );
        fixture.database.drop().await.unwrap();
    }
}
