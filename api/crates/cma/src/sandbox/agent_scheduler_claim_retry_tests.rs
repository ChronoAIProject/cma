use super::tests::{settle, Behavior, Probe};
use super::*;

#[tokio::test(start_paused = true)]
async fn workspace_wait_claim_retry_does_not_need_a_second_discovery() {
    let probe = Arc::new(Probe::default());
    let id = probe.put("agt_wait", Behavior::RecoverOnClaimRetry);
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe.scheduler(1).spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    tokio::time::advance(Duration::from_millis(90)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    tokio::time::advance(Duration::from_millis(170)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 2);
    assert!(probe.completed.lock().unwrap().contains(&id));

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn workspace_wait_claim_retry_is_spent_when_the_same_revision_still_conflicts() {
    let probe = Arc::new(Probe::default());
    let id = probe.put("agt_wait", Behavior::ClaimExhausted);
    let (shutdown, signal) = watch::channel(false);
    let scheduler = probe.scheduler(1).spawn(signal);
    settle().await;
    assert_eq!(probe.calls(&id), 1);

    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 2);
    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 2);

    tokio::time::advance(Duration::from_millis(500)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 3, "normal discovery resumes");
    tokio::time::advance(Duration::from_millis(250)).await;
    settle().await;
    assert_eq!(probe.calls(&id), 3, "same revision cannot rearm the retry");

    shutdown.send(true).unwrap();
    scheduler.await.unwrap();
}

mod native_acquisition {
    use crate::store::agent_ownership::MongoAgentOwnership;
    use layer2_core::{
        agent_ownership::{AgentPlacementTarget, Member, OwnershipStore, PROTOCOL_VERSION},
        sandbox_shard_id, AgentId, SandboxId,
    };
    use mongodb::bson::{doc, Document};
    use mongodb::event::command::CommandEvent;
    use mongodb::options::{ClientOptions, EventHandler};
    use mongodb::Client;
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc,
        },
        time::Duration,
    };

    fn member(instance_id: &str) -> Member {
        Member {
            instance_id: instance_id.into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://example.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 10,
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires disposable replica set via CHRONO_TEST_MONGODB_FAILPOINT_URI"]
    async fn acquisition_retry_rechecks_assignment_after_known_abort() {
        let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI")
            .expect("CHRONO_TEST_MONGODB_FAILPOINT_URI must name a disposable replica set");
        let admin_client = Client::with_uri_str(&uri).await.unwrap();
        let admin = admin_client.database("admin");
        let name = format!("cma_e2_retry_{}", uuid::Uuid::new_v4().simple());
        let database = admin_client.database(&name);
        let joiner = MongoAgentOwnership::open(&admin_client, &name)
            .await
            .unwrap();
        joiner.register(member("a")).await.unwrap();
        database.create_collection("agents").await.unwrap();
        let target = AgentPlacementTarget {
            agent_id: AgentId("agt_e2_retry".into()),
            sandbox_id: SandboxId("sbx-e2-rebalance-0731".into()),
        };
        let shard = i32::from(sandbox_shard_id(target.sandbox_id.as_str()));
        assert_eq!(shard, 4);
        database
            .collection::<Document>("agents")
            .insert_one(doc! {
                "_id": target.agent_id.as_str(),
                "sandbox_id": target.sandbox_id.as_str(),
                "record": {"sandbox_id": target.sandbox_id.as_str()},
                "shard_id": shard,
            })
            .await
            .unwrap();

        let joined = Arc::new(AtomicBool::new(false));
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        options.command_event_handler = Some(EventHandler::callback({
            let joiner = joiner.clone();
            let joined = joined.clone();
            move |event| {
                if let CommandEvent::Failed(event) = event {
                    if event.command_name == "findAndModify"
                        && event.failure.contains_label("TransientTransactionError")
                    {
                        // The driver calls this synchronously before it returns the abort.
                        let registered = tokio::task::block_in_place(|| {
                            tokio::runtime::Handle::current().block_on(async {
                                tokio::time::timeout(
                                    Duration::from_secs(1),
                                    joiner.register(member("b")),
                                )
                                .await
                                .is_ok_and(|result| result.is_ok())
                            })
                        });
                        joined.store(registered, Ordering::Release);
                    }
                }
            }
        }));
        let attempting_client = Client::with_options(options).unwrap();
        let store = MongoAgentOwnership::open(&attempting_client, &name)
            .await
            .unwrap();
        admin
            .run_command(doc! {
                "configureFailPoint": "failCommand",
                "mode": {"times": 1},
                "data": {
                    "failCommands": ["findAndModify"],
                    "appName": &name,
                    "errorCode": 112,
                    "errorLabels": ["TransientTransactionError"],
                },
            })
            .await
            .unwrap();

        let result = store.acquire_target(&target, "a").await;
        admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        assert_eq!(result, Ok(None));
        assert!(joined.load(Ordering::Acquire));
        assert!(store.owner(&target.agent_id).await.unwrap().is_none());
        let membership = store.membership().await.unwrap();
        assert_eq!(
            membership
                .members
                .iter()
                .find(|member| member.instance_id == "a")
                .unwrap()
                .owned_agents,
            0,
        );
        let retained = store.acquire_target(&target, "b").await.unwrap().unwrap();
        assert_eq!(retained.token.instance_id, "b");
        assert_eq!(retained.token.epoch, 1);
        database.drop().await.unwrap();
    }
}
