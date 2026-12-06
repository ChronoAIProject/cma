use super::*;
use crate::dependency_test_support::worker_stack::{self, Workers, TWO_MIB};
use crate::store::agent_observation::MongoAgentObservation;
use layer2_core::agent_ownership::OwnershipStore;
use layer2_core::sandbox::agent_observation::AgentObservationStore;
use layer2_core::sandbox::store::{
    AgentWorkMutation, AgentWorkPublicationLineage, AgentWorkPublicationParents,
};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use std::sync::atomic::AtomicI32;
use std::time::Duration;
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug)]
enum Writer {
    PublishConnection,
    Release,
    Refresh,
}

struct Collision {
    reached: oneshot::Sender<()>,
    resume: std::sync::mpsc::Receiver<()>,
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable loopback replica set"]
fn concurrent_startup_serializes_with_member_writers() {
    let workers = Workers::new(TWO_MIB);
    worker_stack::setup_runtime().block_on(async {
        let mut escaped = Vec::new();
        for writer in [Writer::PublishConnection, Writer::Release, Writer::Refresh] {
            if Box::pin(race_member_writer(writer, &workers.runtime)).await {
                escaped.push(writer);
            }
        }
        assert!(
            escaped.is_empty(),
            "writers entered a startup snapshot: {escaped:?}"
        );
    });
}

async fn race_member_writer(writer: Writer, startup_workers: &tokio::runtime::Runtime) -> bool {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.hosts.iter().all(|address| matches!(address,
        mongodb::options::ServerAddress::Tcp { host, .. }
            if matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
    )));
    let collision = Arc::new(Mutex::new(None::<Collision>));
    let monitor = collision.clone();
    let paused_request = Arc::new(AtomicI32::new(0));
    let request = paused_request.clone();
    let write_conflicts = Arc::new(AtomicUsize::new(0));
    let conflicts = write_conflicts.clone();
    options.command_event_handler =
        Some(mongodb::event::EventHandler::callback(
            move |event| match event {
                CommandEvent::Started(event)
                    if member_fence_contention::member_fence(&event).is_some() =>
                {
                    let paused = monitor.lock().unwrap().take();
                    if let Some(Collision { reached, resume }) = paused {
                        request.store(event.request_id, Ordering::SeqCst);
                        tokio::task::block_in_place(|| {
                            reached.send(()).unwrap();
                            resume.recv_timeout(Duration::from_secs(1)).unwrap();
                        });
                    }
                }
                CommandEvent::Failed(event)
                    if event.request_id == request.load(Ordering::SeqCst) =>
                {
                    let code = match event.failure.kind.as_ref() {
                        ErrorKind::Command(error) => error.code,
                        ErrorKind::Write(WriteFailure::WriteError(error)) => error.code,
                        _ => return,
                    };
                    if code == 112 && event.failure.contains_label("TransientTransactionError") {
                        conflicts.fetch_add(1, Ordering::SeqCst);
                    }
                }
                _ => {}
            },
        ));
    let fixture = Arc::new(
        ScopedDeleteFixture::with_member_write_admission(Client::with_options(options).unwrap())
            .await,
    );
    let target = fixture
        .harness
        .admit("competing-member-owner", Vec::new())
        .await;
    let candidate = fixture.candidate(&target.id).await;
    let owner = fixture
        .coordinator
        .acquire(&target.id)
        .await
        .unwrap()
        .unwrap();
    let store = &fixture.harness.store;
    let observer = MongoAgentObservation::open(store.clone(), fixture.coordinator.clone())
        .await
        .unwrap();
    let observation = observer
        .destination(&target.id, &target.created_at)
        .await
        .unwrap();
    let proposal = if matches!(writer, Writer::PublishConnection) {
        Some(Box::pin(connection_proposal(&fixture, &candidate, &owner)).await)
    } else {
        None
    };

    let mut candidates = Vec::new();
    for key in [
        "startup-writer-race-a",
        "startup-writer-race-b",
        "startup-writer-race-c",
    ] {
        let agent = fixture.harness.admit(key, Vec::new()).await;
        assert!(fixture
            .coordinator
            .acquire(&agent.id)
            .await
            .unwrap()
            .is_some());
        candidates.push(fixture.candidate(&agent.id).await);
    }
    let (reached, snapshot_open) = oneshot::channel();
    let (resume, paused) = std::sync::mpsc::channel();
    *collision.lock().unwrap() = Some(Collision {
        reached,
        resume: paused,
    });
    let starts: Vec<_> = candidates
        .into_iter()
        .map(|candidate| {
            let fixture = fixture.clone();
            startup_workers.spawn(async move {
                assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
                assert_eq!(
                    fixture.harness.stored(&candidate.id).await.status,
                    AgentStatus::Ready
                );
            })
        })
        .collect();
    tokio::time::timeout(Duration::from_secs(5), snapshot_open)
        .await
        .unwrap()
        .unwrap();
    // Poll the competing operation on a worker, just as the startup
    // operations are. The debug publication stack is deep enough to
    // overflow when nested inside the test thread's timeout future.
    let store = store.clone();
    let mut competing = tokio::spawn(async move {
        match writer {
            Writer::PublishConnection => {
                let (proposal, parents) = proposal.unwrap();
                owner
                    .run(store.commit_agent_connection_work(proposal, parents))
                    .await
                    .unwrap()
                    .unwrap();
            }
            Writer::Release => {
                store
                    .agent_ownership
                    .as_ref()
                    .unwrap()
                    .release(&owner.token)
                    .await
                    .unwrap();
            }
            Writer::Refresh => {
                let result = observer
                    .refresh(std::slice::from_ref(&observation.authority.token))
                    .await
                    .unwrap();
                assert_eq!(result.len(), 1);
            }
        }
    });
    let before_resume = tokio::time::timeout(Duration::from_millis(350), &mut competing).await;
    resume.send(()).unwrap();
    let escaped = match before_resume {
        Ok(result) => {
            result.unwrap();
            true
        }
        Err(_) => {
            tokio::time::timeout(Duration::from_secs(4), competing)
                .await
                .unwrap()
                .unwrap();
            false
        }
    };
    for start in starts {
        start.await.unwrap();
    }
    let conflicts = write_conflicts.load(Ordering::SeqCst);
    assert_eq!(
        conflicts,
        usize::from(escaped),
        "{writer:?}: startup member write conflicts"
    );
    fixture.database.drop().await.unwrap();
    escaped
}

async fn connection_proposal(
    fixture: &ScopedDeleteFixture,
    candidate: &ScopedCandidate<AgentId>,
    owner: &Arc<layer2_core::agent_ownership::Authority>,
) -> (AgentWorkMutation, AgentWorkPublicationParents) {
    let store = &fixture.harness.store;
    let placement = fixture
        .routing
        .snapshot(tokio::time::Instant::now())
        .unwrap();
    let scope = placement.work_scope().unwrap();
    let now = SystemTime::now();
    let claim = owner
        .run(store.claim_in(&scope, candidate, now, None))
        .await
        .expect("startup authority remains live")
        .unwrap_or_else(|error| panic!("claim connection publication: {}", error.store_error))
        .expect("startup claim for connection publication");
    let at = rfc3339_at(now);
    let expires = rfc3339_at(now + Duration::from_secs(120));
    let holder = &owner.token.instance_id;
    let fence = claim.lease.op_fence;
    let lease = doc! {"holder": holder, "fence": fence as i64, "expires_at": &expires};
    // Connection publication still verifies the persisted worker lease along
    // with the numbered operation. Attach that lease to the test's real claim.
    let result = fixture
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! {"_id": candidate.id.as_str()},
            doc! {"$set": {
                "record.work.lease": lease,
                "work_lease_holder": holder, "work_lease_fence": fence as i64,
                "work_lease_expires_at": &expires, "agent_manager_work_epoch": owner.token.epoch as i64,
            }},
        ).await.unwrap();
    assert_eq!(result.modified_count, 1);
    let mut next = fixture.harness.stored(&candidate.id).await;
    assert!(next.work.owns(holder, fence));
    next.work.resolved_skills = Some(Vec::new());
    next.revision += 1;
    next.updated_at.clone_from(&at);
    let parents = AgentWorkPublicationParents {
        sandbox_revision: claim.sandbox.revision,
        workspace_revision: claim.workspace.revision,
        worktree_revision: claim.worktree.revision,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    (
        AgentWorkMutation {
            expected_agent_revision: claim.agent.revision,
            holder: holder.clone(),
            fence,
            agent: next,
            worktree: None,
            appended_at: at,
            sandbox_event: None,
            agent_logs: Vec::new(),
        },
        parents,
    )
}
