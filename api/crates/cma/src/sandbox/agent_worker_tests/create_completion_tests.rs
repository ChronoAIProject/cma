use super::*;
use layer2_core::sandbox::store::{AgentCreateAdmission, SandboxStoreError};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::Notify;
use tracing_subscriber::fmt::MakeWriter;

#[derive(Clone)]
struct EventCapture(Arc<Mutex<Vec<u8>>>);

impl<'a> MakeWriter<'a> for EventCapture {
    type Writer = Self;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

impl Write for EventCapture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl EventCapture {
    fn events(&self) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .filter(|line| line.contains("event=\"agent_create_completed\""))
            .map(str::to_owned)
            .collect()
    }
}

pub(super) async fn ordinary_completion_is_after_ready_has_open_phases_and_does_not_repeat() {
    let capture = EventCapture(Arc::new(Mutex::new(Vec::new())));
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(capture.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let fixture = super::first_message_contention_tests::scoped_startup::Fixture::new(
        mongodb::Client::with_uri_str(&uri).await.unwrap(),
    )
    .await;
    let h = &fixture.harness;
    let admitted = h.admit("create-completion-test", vec![]).await;
    let lease = fixture.admitted_lease(&admitted.id).await;
    let key = lease
        .effect_keys(admitted.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let (settled, release) = h
        .backend
        .pause_open_agent_complete_reply(&h.runtime, key.as_str());
    tokio::time::timeout(Duration::from_secs(10), async {
        let startup = fixture.run_startup(&admitted.id);
        tokio::pin!(startup);
        tokio::select! {
            settled = settled => settled.expect("receiver Open settled"),
            result = &mut startup => panic!("startup completed before the Open reply: {result:?}"),
        }
        let before = h.stored(&admitted.id).await;
        assert_eq!(before.status, AgentStatus::Starting);
        assert!(before.conversation.conversation_id.is_none());
        assert!(capture.events().is_empty());
        release.send(()).unwrap();
        assert!(matches!(
            startup.await,
            super::super::agent_worker::ScheduleOutcome::Completed
        ));
    })
    .await
    .expect("bounded Ready publication");
    assert_eq!(h.stored(&admitted.id).await.status, AgentStatus::Ready);
    tokio::time::timeout(Duration::from_secs(2), async {
        while capture.events().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("completion task must emit after the acknowledged Ready commit");
    let events = capture.events();
    assert_eq!(events.len(), 1);
    let event = &events[0];
    assert!(event.contains("ready_path=\"ordinary\""));
    assert!(event.contains("boundary=\"ready_commit_ack\""));
    assert!(event.contains("open_conversation_ms="));
    assert!(event.contains("open_runtime_ms="));
    assert!(event.contains("timing_valid=false"));
    assert!(!event.contains("total_ms="));

    assert!(fixture.run_startup_if_due(&admitted.id).await.is_none());
    fixture.reconcile_connections().await;
    tokio::task::yield_now().await;
    assert_eq!(capture.events().len(), 1);
    fixture.database.drop().await.unwrap();
}

struct PendingAdmissions {
    calls: AtomicUsize,
    active: AtomicUsize,
    max_active: AtomicUsize,
    released: AtomicBool,
    return_error: AtomicBool,
    wake: Notify,
}

struct ActiveLookup(Arc<PendingAdmissions>);

impl Drop for ActiveLookup {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

impl PendingAdmissions {
    fn record_active(&self) {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        let mut maximum = self.max_active.load(Ordering::SeqCst);
        while active > maximum {
            match self.max_active.compare_exchange(
                maximum,
                active,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(observed) => maximum = observed,
            }
        }
    }

    async fn lookup(
        self: Arc<Self>,
        _agent: Agent,
    ) -> Result<Option<AgentCreateAdmission>, SandboxStoreError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.record_active();
        let _active = ActiveLookup(self.clone());
        while !self.released.load(Ordering::SeqCst) {
            let notified = self.wake.notified();
            if self.released.load(Ordering::SeqCst) {
                break;
            }
            notified.await;
        }
        if self.return_error.load(Ordering::SeqCst) {
            Err(SandboxStoreError::Unavailable(
                "test admission failure".into(),
            ))
        } else {
            Ok(None)
        }
    }

    fn release_with_error(&self) {
        self.return_error.store(true, Ordering::SeqCst);
        self.released.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }

    fn hold(&self) {
        self.return_error.store(false, Ordering::SeqCst);
        self.released.store(false, Ordering::SeqCst);
    }

    fn release_success(&self) {
        self.return_error.store(false, Ordering::SeqCst);
        self.released.store(true, Ordering::SeqCst);
        self.wake.notify_waiters();
    }
}

#[tokio::test(flavor = "current_thread")]
async fn admission_lookup_saturation_keeps_ready_path_nonwaiting_and_falls_back_once() {
    let capture = EventCapture(Arc::new(Mutex::new(Vec::new())));
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(capture.clone())
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let harness = Harness::new(Arc::new(EmptyAgentSkillResolver)).await;
    let admissions = Arc::new(PendingAdmissions {
        calls: AtomicUsize::new(0),
        active: AtomicUsize::new(0),
        max_active: AtomicUsize::new(0),
        released: AtomicBool::new(false),
        return_error: AtomicBool::new(false),
        wake: Notify::new(),
    });
    let pending = admissions.clone();
    harness
        .worker
        .set_completion_admission_lookup(move |agent| pending.clone().lookup(agent));
    let agent = harness.admit("held-admission", vec![]).await;

    for _ in 0..33 {
        harness
            .worker
            .schedule_completion_event_for_test(agent.clone());
    }
    tokio::time::timeout(Duration::from_secs(1), async {
        while admissions.calls.load(Ordering::SeqCst) < 32 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the first 32 admission reads should be pending");
    assert_eq!(admissions.calls.load(Ordering::SeqCst), 32);
    assert_eq!(admissions.max_active.load(Ordering::SeqCst), 32);

    // The 33rd completion is emitted synchronously on saturation, proving
    // that a held admission read cannot delay the Ready caller.
    assert_eq!(capture.events().len(), 1);
    assert!(capture.events()[0].contains("timing_valid=false"));
    assert!(!capture.events()[0].contains("total_ms="));

    admissions.release_with_error();
    tokio::time::timeout(Duration::from_secs(1), async {
        while capture.events().len() < 33 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("pending admission failures should emit one unavailable event each");
    tokio::task::yield_now().await;
    let events = capture.events();
    assert_eq!(events.len(), 33);
    assert!(events
        .iter()
        .all(|event| { event.contains("timing_valid=false") && !event.contains("total_ms=") }));
    assert_eq!(admissions.active.load(Ordering::SeqCst), 0);
    assert_eq!(admissions.calls.load(Ordering::SeqCst), 32);

    // A completed error releases its permit for the next completion.
    harness
        .worker
        .schedule_completion_event_for_test(agent.clone());
    tokio::time::timeout(Duration::from_secs(1), async {
        while admissions.calls.load(Ordering::SeqCst) < 33 || capture.events().len() < 34 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a post-error lookup should acquire a released permit");
    assert_eq!(admissions.calls.load(Ordering::SeqCst), 33);

    // Hold one lookup past the production deadline. Its cancellation guard
    // releases the permit, and timeout emits exactly one unavailable event.
    admissions.hold();
    harness
        .worker
        .schedule_completion_event_for_test(agent.clone());
    tokio::time::timeout(Duration::from_secs(1), async {
        while admissions.calls.load(Ordering::SeqCst) < 34 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the timeout case should start a fresh admission lookup");
    tokio::time::timeout(Duration::from_secs(1), async {
        while capture.events().len() < 35 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the held lookup should emit after the whole-read timeout");
    assert_eq!(admissions.active.load(Ordering::SeqCst), 0);
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        capture.events().len(),
        35,
        "timeout must not emit a late duplicate"
    );

    // The permit released by timeout is reusable too.
    admissions.release_success();
    harness.worker.schedule_completion_event_for_test(agent);
    tokio::time::timeout(Duration::from_secs(1), async {
        while admissions.calls.load(Ordering::SeqCst) < 35 || capture.events().len() < 36 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("a post-timeout lookup should acquire a released permit");
    assert_eq!(admissions.calls.load(Ordering::SeqCst), 35);
    assert_eq!(admissions.active.load(Ordering::SeqCst), 0);
    let events = capture.events();
    assert_eq!(events.len(), 36);
    assert!(events
        .iter()
        .all(|event| { event.contains("timing_valid=false") && !event.contains("total_ms=") }));
}

pub(super) async fn selected_full_legacy_history_publishes_the_confirmed_open() {
    use super::first_message_contention_tests::scoped_startup;
    use futures_util::TryStreamExt;
    use mongodb::bson::{doc, Document};
    use mongodb::Client;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let fixture = scoped_startup::Fixture::with_segment_adoption(client.clone(), true).await;
    let agent = fixture
        .harness
        .admit_with_first_message("full-ready-history", Vec::new(), Some("Original prompt"))
        .await;
    let lease = fixture.admitted_lease(&agent.id).await;
    let original = fixture.command(&agent).await.unwrap();
    let full = crate::store::fill_agent_capacity_to_fixture(
        &fixture.harness.store,
        agent,
        Some(10_000),
        None,
    )
    .await;
    crate::store::native_prepared::tests::open_ready_fixture::adoption_policy(
        &client,
        fixture.database.name(),
        full.id.as_str(),
        0,
        true,
    )
    .await;
    let logs = fixture.database.collection::<Document>("agent_log");
    let filter = doc! {"agent_id": full.id.as_str(), "seq": {"$lte": 10_000_i64}};
    let prefix: Vec<_> = logs
        .find(filter.clone())
        .sort(doc! {"seq": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();

    assert!(matches!(
        fixture.run_startup(&full.id).await,
        super::super::agent_worker::ScheduleOutcome::Completed
    ));
    let ready = fixture.harness.stored(&full.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    assert_eq!(ready.conversation.last_seq, full.conversation.last_seq + 2);
    assert_eq!(
        ready.conversation.first_message,
        full.conversation.first_message
    );
    let snapshot = fixture
        .harness
        .backend
        .snapshot(&fixture.harness.runtime)
        .await
        .unwrap();
    assert_eq!(snapshot.agents.len(), 1);
    let slot = layer3_adapter::AgentSlot::new(full.id.as_str());
    let conversation = snapshot.agents[&slot].to_string();
    assert_eq!(
        ready.conversation.conversation_id.as_deref(),
        Some(conversation.as_str())
    );
    let command = fixture.command(&ready).await.unwrap();
    assert_eq!(command.get("_id"), original.get("_id"));
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        lease.op_fence as i64
    );
    let retained: Vec<Document> = logs
        .find(filter)
        .sort(doc! {"seq": 1})
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(retained, prefix);
    let head = fixture
        .database
        .collection::<Document>("agent_log_heads")
        .find_one(doc! {"agent_id": full.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(head.get_i64("active_start_seq").unwrap(), 10_001);
    assert_eq!(head.get_i64("active_count").unwrap(), 2);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn first_prompt_commits_with_ready() {
    use super::first_message_contention_tests::scoped_startup;
    use super::first_message_publication_tests::startup_hold;
    use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore;
    use layer2_core::sandbox::agent_io::CommandClaimRequest;
    use mongodb::Client;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    for first in [Some("Original startup prompt"), None] {
        let mut fixture =
            scoped_startup::Fixture::new(Client::with_uri_str(&uri).await.unwrap()).await;
        super::first_message_cases::enable_startup_budget(&fixture.database).await;
        let agent = fixture.admit("atomic-ready", first).await;
        let lease = fixture.admitted_lease(&agent.id).await;
        let key = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("open_agent_complete");
        let slot = AgentSlot::new(agent.id.as_str());
        let (settled, release) = fixture.pause_open_reply(key.as_str());
        let before = fixture.command(&agent).await;
        let hold = startup_hold(&fixture, &agent).await;
        assert_eq!(hold.is_some(), first.is_some());
        assert_eq!(
            before
                .as_ref()
                .map(|command| command.get_str("status").unwrap()),
            first.map(|_| "pending_startup")
        );
        let attempt = fixture.run_startup(&agent.id);
        let (outcome, receiver_branch) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::pin!(attempt);
            tokio::select! {
                settled = settled => settled.expect("receiver must settle Open first"),
                finished = &mut attempt => panic!("startup completed before Open reply release: {finished:?}"),
            }
            let starting = fixture.stored(&agent.id).await;
            assert_eq!(starting.status, AgentStatus::Starting);
            assert!(starting.conversation.conversation_id.is_none());
            let worktree = fixture.harness.store.get_worktree(&agent.worktree_id)
                .await.unwrap().expect("admitted Worktree");
            assert_eq!(worktree.status, WorktreeStatus::Creating);
            let receiver_branch = fixture.runtime_snapshot().await.worktrees
                .into_values()
                .find(|resources| resources.agent_id == slot)
                .expect("receiver Worktree while Open reply is held")
                .branch;
            let now = SystemTime::now();
            let authority = fixture.authority(&agent).await;
            assert!(authority.run(fixture.harness.store.claim_next_command(CommandClaimRequest {
                agent_id: agent.id.clone(),
                holder: "held-command-worker".into(),
                now: rfc3339_at(now),
                expires_at: rfc3339_at(now + Duration::from_secs(5)),
            })).await.unwrap().unwrap().is_none());
            release.send(()).unwrap();
            (attempt.await, receiver_branch)
        }).await.expect("bounded Open publication");
        assert!(matches!(
            outcome,
            super::super::agent_worker::ScheduleOutcome::Completed
        ));
        let ready = fixture.stored(&agent.id).await;
        assert_eq!(ready.status, AgentStatus::Ready);
        assert_eq!(ready.worktree_id, agent.worktree_id);
        let worktree = fixture
            .harness
            .store
            .get_worktree(&ready.worktree_id)
            .await
            .unwrap()
            .expect("published Worktree");
        assert_eq!(worktree.status, WorktreeStatus::Ready);
        assert_eq!(worktree.branch, receiver_branch);
        let snapshot = fixture.runtime_snapshot().await;
        assert_eq!(snapshot.agents.len(), 1);
        let conversation = snapshot.agents[&slot].to_string();
        assert_eq!(
            ready.conversation.conversation_id.as_deref(),
            Some(conversation.as_str())
        );
        let after = fixture.command(&agent).await;
        assert_eq!(startup_hold(&fixture, &agent).await, hold);
        if let Some(before) = before {
            let after = after.expect("original command survives Ready publication");
            assert_eq!(after.get("_id"), before.get("_id"));
            assert_eq!(after.get_str("status").unwrap(), "queued");
            assert_eq!(
                after.get_i64("startup_release_fence").unwrap(),
                lease.op_fence as i64
            );
            assert_eq!(fixture.wake.try_recv().unwrap(), agent.id);
        } else {
            assert!(after.is_none());
        }
        assert!(matches!(
            fixture.wake.try_recv(),
            Err(tokio::sync::broadcast::error::TryRecvError::Empty)
        ));
        fixture.database.drop().await.unwrap();
    }
}

mod retained_prompt;
pub(super) use retained_prompt::{
    admit_prompt_free_trigger, admit_trigger_first_prompt, first_prompt_during_ready_reattachment,
};
