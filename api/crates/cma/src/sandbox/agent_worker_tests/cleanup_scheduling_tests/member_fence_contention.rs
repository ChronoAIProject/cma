use super::*;
use crate::dependency_test_support::worker_stack::{self, Site, Workers, TWO_MIB};
use crate::sandbox::agent_process_proof::RestartObservation;
use layer2_core::agent_ownership::OwnershipStore;
use layer2_core::sandbox::{AgentRestartControl, AgentRestartService};
use layer2_core::{Authorization, Caller, Capability};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::event::command::{CommandEvent, CommandStartedEvent};
use mongodb::options::ClientOptions;
use std::sync::Mutex;

enum Collision {
    Disarmed,
    Armed { skip: usize },
    Sent { request_id: i32 },
    Observed(Site),
}

pub(super) fn member_fence(event: &CommandStartedEvent) -> Option<&str> {
    let command = &event.command;
    if command.get_str("update").ok()? != "cma_agent_manager_members"
        || command.get_bool("autocommit").ok()?
    {
        return None;
    }
    let update = command.get_array("updates").ok()?.first()?.as_document()?;
    update
        .get_document("u")
        .ok()?
        .get_document("$inc")
        .ok()?
        .get("effect_revision")?;
    update.get_document("q").ok()?.get_str("_id").ok()
}

async fn fixture() -> (ScopedDeleteFixture, Arc<Mutex<Collision>>) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    assert!(options.hosts.iter().all(|address| matches!(address,
        mongodb::options::ServerAddress::Tcp { host, .. }
            if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
    )));
    let heartbeat_client = Client::with_options(options.clone()).unwrap();
    let collision = Arc::new(Mutex::new(Collision::Disarmed));
    let observed = collision.clone();
    options.command_event_handler = Some(mongodb::event::EventHandler::callback(move |event| {
        match event {
            CommandEvent::Started(event) => {
                let Some(member) = member_fence(&event) else {
                    return;
                };
                {
                    let mut state = observed.lock().unwrap();
                    match &mut *state {
                        Collision::Armed { skip: 0 } => {
                            *state = Collision::Sent {
                                request_id: event.request_id,
                            };
                        }
                        Collision::Armed { skip } => {
                            *skip -= 1;
                            return;
                        }
                        _ => return,
                    }
                }
                // The lifecycle transaction has already read from MongoDB.
                // Advance its member row with a real heartbeat before its
                // transactional update reaches the server.
                tokio::task::block_in_place(|| {
                    tokio::runtime::Handle::current().block_on(async {
                        let ownership = MongoAgentOwnership::open(&heartbeat_client, &event.db)
                            .await
                            .unwrap();
                        ownership.heartbeat(member, false).await.unwrap();
                    });
                });
            }
            CommandEvent::Failed(event) => {
                let mut state = observed.lock().unwrap();
                if matches!(*state, Collision::Sent { request_id } if request_id == event.request_id)
                {
                    let code = match event.failure.kind.as_ref() {
                        ErrorKind::Command(error) => error.code,
                        ErrorKind::Write(WriteFailure::WriteError(error)) => error.code,
                        _ => panic!("unexpected member fence error {:?}", event.failure),
                    };
                    assert_eq!(code, 112);
                    assert!(event.failure.contains_label("TransientTransactionError"));
                    *state = Collision::Observed(worker_stack::site());
                }
            }
            _ => {}
        }
    }));
    let client = Client::with_options(options).unwrap();
    (
        ScopedDeleteFixture::with_member_write_admission(client).await,
        collision,
    )
}

fn with_workers(
    test: impl for<'a> FnOnce(&'a Workers) -> futures_util::future::LocalBoxFuture<'a, ()>,
) {
    let workers = Workers::new(TWO_MIB);
    worker_stack::setup_runtime().block_on(test(&workers));
}

async fn run_after_heartbeat(
    workers: &Workers,
    fixture: &Arc<ScopedDeleteFixture>,
    collision: &Mutex<Collision>,
    agent: &Agent,
    skip: usize,
) {
    let candidate = fixture.candidate(&agent.id).await;
    // The first fence claims the admitted worker operation. Target the
    // subsequent effect transaction, after the claim has committed.
    *collision.lock().unwrap() = Collision::Armed { skip: skip + 1 };
    let fixture = fixture.clone();
    let (entry, result) = workers
        .runtime
        .spawn(async move {
            let entry = worker_stack::site();
            (entry, fixture.try_run(&candidate).await)
        })
        .await
        .unwrap();
    let Collision::Observed(fence) = &*collision.lock().unwrap() else {
        panic!("the heartbeat must produce a transient WriteConflict on the selected member fence");
    };
    workers.verify([
        ("scoped Agent control".into(), entry),
        ("MongoDB WriteConflict".into(), fence.clone()),
    ]);
    assert_eq!(result.unwrap(), ScheduleOutcome::Completed);
}

async fn restart_after_heartbeat(workers: &Workers, skip: usize) {
    let (fixture, collision) = fixture().await;
    let fixture = Arc::new(fixture);
    let stopped = admit_stopped(&fixture, "restart-member-fence").await;
    let store = &fixture.harness.store;
    let service = AgentRestartService::new(
        store.clone(),
        Arc::new(RestartObservation {
            store: store.clone(),
        }),
    );
    let caller = Caller {
        subject: stopped.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let accepted = service
        .restart(&caller, &stopped.id, "restart")
        .await
        .unwrap();
    run_after_heartbeat(workers, &fixture, &collision, &stopped, skip).await;
    let ready = fixture.harness.stored(&stopped.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert!(ready.work.is_settled());
    assert_eq!(
        ready.conversation.runtime_generation,
        Some(accepted.next_incarnation)
    );
    assert_eq!(
        ready.conversation.conversation_id,
        stopped.conversation.conversation_id
    );
    let row = fixture.row(&ready.id).await;
    assert!(row.contains_key("agent_restart_finality"));
    assert!(!row.contains_key("agent_restart_rollback_finality"));
    fixture.database.drop().await.unwrap();
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn restart_dispatch_retries_member_heartbeat_conflict() {
    with_workers(|workers| Box::pin(restart_after_heartbeat(workers, 0)));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn restart_ready_retries_member_heartbeat_conflict() {
    // Let the dispatch fence complete so the collision is at Ready publication.
    with_workers(|workers| Box::pin(restart_after_heartbeat(workers, 1)));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn delete_retries_member_heartbeat_conflict() {
    with_workers(|workers| {
        Box::pin(async move {
            let (fixture, collision) = fixture().await;
            let fixture = Arc::new(fixture);
            let deleting = admit_delete(&fixture, "delete-member-fence").await;
            run_after_heartbeat(workers, &fixture, &collision, &deleting, 0).await;
            let deleted = fixture.harness.stored(&deleting.id).await;
            assert_eq!(deleted.status, AgentStatus::Deleted);
            assert!(deleted.work.is_settled());
            assert!(fixture
                .row(&deleting.id)
                .await
                .contains_key("agent_delete_finality"));
            fixture.database.drop().await.unwrap();
        })
    });
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn owner_stop_retries_member_heartbeat_conflict() {
    with_workers(|workers| {
        Box::pin(async move {
            let (fixture, collision) = fixture().await;
            let fixture = Arc::new(fixture);
            let harness = &fixture.harness;
            let agent = harness.admit("stop-member-fence", Vec::new()).await;
            assert_eq!(
                fixture.run(&fixture.candidate(&agent.id).await).await,
                ScheduleOutcome::Completed
            );
            let ready = harness.stored(&agent.id).await;
            harness
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&ready),
                    reason: AgentStopReason::Owner,
                    requested_at: layer2_core::now_rfc3339(),
                })
                .await
                .unwrap();
            run_after_heartbeat(workers, &fixture, &collision, &ready, 0).await;
            let stopped = harness.stored(&ready.id).await;
            assert_eq!(stopped.status, AgentStatus::Stopped);
            assert!(stopped.work.is_settled());
            assert!(fixture
                .row(&ready.id)
                .await
                .contains_key("owner_stop_acknowledgement"));
            fixture.database.drop().await.unwrap();
        })
    });
}
