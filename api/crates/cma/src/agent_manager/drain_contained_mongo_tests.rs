use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::fixture as seed_sandbox_and_agent;
use layer2_core::agent_ownership::Authority;
use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
use mongodb::{
    bson::doc,
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::atomic::AtomicUsize;
use tokio::sync::Notify;

struct Receiver {
    entered: Notify,
    resume: Notify,
    calls: AtomicUsize,
    lifecycle_exited: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl ReceiverRevocation for Receiver {
    fn identity(&self) -> String {
        "contained-drain-receiver".into()
    }
    async fn revoke(&self) -> layer3_adapter::Result<()> {
        assert!(self.lifecycle_exited.load(Ordering::Acquire));
        self.calls.fetch_add(1, Ordering::AcqRel);
        self.entered.notify_one();
        self.resume.notified().await;
        Ok(())
    }
}

struct Exited(Arc<AtomicBool>);
impl Drop for Exited {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn fixture(
    pacing: bool,
    receiver_only: bool,
    policy: MaintenancePolicy,
    uri_variable: &str,
    readback_fault: Option<Arc<DrainReadbackFault>>,
) -> (
    mongodb::Client,
    String,
    Arc<AgentManager>,
    Arc<Authority>,
    Arc<Receiver>,
) {
    let uri = std::env::var(uri_variable).expect("test requires a disposable Mongo replica set");
    let name = format!("cma_manager_drain_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.retry_reads = Some(false);
    options.retry_writes = Some(false);
    if let Some(fault) = readback_fault {
        let admin = mongodb::Client::with_uri_str(&uri)
            .await
            .unwrap()
            .database("admin");
        let app_name = name.clone();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
            let CommandEvent::Succeeded(commit) = event else {
                return;
            };
            if commit.command_name != "commitTransaction"
                || commit.reply.contains_key("writeConcernError")
                || !fault.armed.swap(false, Ordering::AcqRel)
            {
                return;
            }
            // The synchronous handler holds the original client's reply.
            // Use the separate admin client on the multi-thread test runtime.
            let armed = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(async {
                    admin
                        .run_command(doc! {
                            "configureFailPoint": "failCommand",
                            "mode": {"times": 1_i32},
                            "data": {
                                "failCommands": ["find"],
                                "appName": &app_name,
                                "namespace": format!("{app_name}.cma_agent_manager_members"),
                                "errorCode": BAD_VALUE,
                            },
                        })
                        .await
                        .unwrap()
                })
            });
            fault
                .count_before_read
                .set(failpoint_count(&armed))
                .unwrap();
        }));
    }
    let client = mongodb::Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (_, agent) = seed_sandbox_and_agent(&store, "contained-drain").await;
    store.fixture_agent_placement(&agent).await;
    let store = Arc::new(
        store
            .enable_agent_ownership("contained-drain-member".into())
            .await
            .unwrap(),
    );
    let manager = AgentManager::register_with_policy(
        store,
        Arc::new(LiveAgentRegistry::default()),
        "http://manager.invalid:8080".into(),
        2,
        pacing,
        policy,
    )
    .await
    .unwrap();
    if receiver_only {
        manager.enable_receiver_containment();
    }
    let lifecycle = crate::agent_lifecycle::LifecycleDrain::fixture(1);
    let exited = Arc::new(AtomicBool::new(false));
    let guard = Exited(exited.clone());
    assert!(lifecycle.spawn_fixture(async move {
        let _guard = guard;
        std::future::pending::<()>().await;
    }));
    manager.register_lifecycle(lifecycle).unwrap();
    assert!(!manager.coordinator.is_registered());
    assert!(!manager.is_ready());
    assert!(manager.state.supervisor.lock().await.is_none());
    assert!(manager
        .coordinator
        .store
        .membership()
        .await
        .unwrap()
        .members
        .is_empty());
    let (first, concurrent) = tokio::join!(manager.activate(), manager.activate());
    first.unwrap();
    concurrent.unwrap();
    let task = manager.state.supervisor.lock().await.as_ref().unwrap().id();
    manager.activate().await.unwrap();
    assert_eq!(manager.state.supervisor.lock().await.as_ref().unwrap().id(), task);
    let authority = manager
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    let receiver = Arc::new(Receiver {
        entered: Notify::new(),
        resume: Notify::new(),
        calls: AtomicUsize::new(0),
        lifecycle_exited: exited,
    });
    authority.register_receiver(receiver.clone()).unwrap();
    authority
        .begin_receiver_confirmation(&receiver.identity())
        .unwrap();
    authority.receiver_confirmed(&receiver.identity());
    (client, name, manager, authority, receiver)
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn cancelled_prestop_and_process_shutdown_share_actual_manager_episode_and_complete_custody()
{
    for (pacing, receiver_only, policy) in [
        (false, false, MaintenancePolicy::ContainFailures),
        (false, true, MaintenancePolicy::ContainFailures),
        (true, false, MaintenancePolicy::ContainFailures),
        (true, true, MaintenancePolicy::ContainFailures),
        (false, false, MaintenancePolicy::Legacy),
    ] {
        let (client, name, manager, authority, receiver) = fixture(
            pacing,
            receiver_only,
            policy,
            "CHRONO_TEST_MONGODB_URI",
            None,
        )
        .await;
        let first = tokio::spawn({
            let manager = manager.clone();
            async move { manager.drain().await }
        });
        tokio::time::timeout(Duration::from_secs(3), receiver.entered.notified())
            .await
            .unwrap();
        let original_until = manager.state.drain_episode.get().unwrap().until;
        assert!(!manager.is_ready() && !authority.is_current());
        let membership = manager.coordinator.store.membership().await.unwrap();
        let member = membership
            .members
            .iter()
            .find(|row| row.instance_id == authority.token.instance_id)
            .expect("the draining incarnation must be durable before receiver revocation");
        assert!(member.draining);
        assert!(!member.can_claim(membership.now_ms));
        first.abort();
        assert!(first.await.unwrap_err().is_cancelled());
        assert!(manager
            .coordinator
            .store
            .owner(&authority.token.agent_id)
            .await
            .unwrap()
            .is_some());
        receiver.resume.notify_one();
        manager
            .drain_contained(
                DrainCause::Shutdown,
                Instant::now() + Duration::from_secs(63),
            )
            .await
            .unwrap();
        assert_eq!(manager.state.drain_episode.get().unwrap().until, original_until);
        assert_eq!(receiver.calls.load(Ordering::Acquire), 2);
        assert!(manager.state.supervisor.lock().await.is_none());
        assert!(manager.coordinator.owned().await.is_empty());
        assert!(manager
            .coordinator
            .store
            .owner(&authority.token.agent_id)
            .await
            .unwrap()
            .is_none());
        manager.drain().await.unwrap();
        assert_eq!(receiver.calls.load(Ordering::Acquire), 2);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn supervisor_fatal_result_is_retained_after_successful_cleanup() {
    let (client, name, manager, authority, receiver) = fixture(
        false,
        true,
        MaintenancePolicy::ContainFailures,
        "CHRONO_TEST_MONGODB_URI",
        None,
    )
    .await;
    // The actual supervisor's result is observed independently of the failure
    // watch. Simulate a fatal return racing the start of shutdown.
    let supervisor = manager.state.supervisor.lock().await.take().unwrap();
    supervisor.abort();
    assert!(supervisor.await.unwrap_err().is_cancelled());
    *manager.state.supervisor.lock().await = Some(tokio::spawn(async { Err(()) }));
    let first = tokio::spawn({
        let manager = manager.clone();
        async move { manager.drain().await }
    });
    tokio::time::timeout(Duration::from_secs(3), receiver.entered.notified())
        .await
        .unwrap();
    assert!(manager.state.supervisor.lock().await.is_none());
    first.abort();
    assert!(first.await.unwrap_err().is_cancelled());
    receiver.resume.notify_one();
    let error = manager.drain().await.unwrap_err();
    assert_eq!(
        error,
        "Agent Manager supervisor reported an ownership failure"
    );
    assert!(manager.coordinator.owned().await.is_empty());
    assert!(manager
        .coordinator
        .store
        .owner(&authority.token.agent_id)
        .await
        .unwrap()
        .is_none());
    assert!(manager.state.supervisor.lock().await.is_none());
    assert_eq!(manager.drain().await.unwrap_err(), error);
    client.database(&name).drop().await.unwrap();
}

// MongoDB error_codes.yml assigns BadValue to 2. It is not a transient transaction error.
const BAD_VALUE: i32 = 2;

#[derive(Default)]
struct DrainReadbackFault {
    armed: AtomicBool,
    count_before_read: OnceLock<i64>,
}

fn failpoint_count(reply: &mongodb::bson::Document) -> i64 {
    reply
        .get_i64("count")
        .or_else(|_| reply.get_i32("count").map(i64::from))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn drain_uses_durable_readback_and_retains_custody_if_withdrawal_failed() {
    const URI: &str = "CHRONO_TEST_MONGODB_FAILPOINT_URI";
    for expect_draining in [false, true] {
        let readback_fault = expect_draining.then(|| Arc::new(DrainReadbackFault::default()));
        let (client, name, manager, authority, receiver) = fixture(
            false,
            false,
            MaintenancePolicy::ContainFailures,
            URI,
            readback_fault.clone(),
        )
        .await;
        manager.stop_admission();
        let supervisor = manager.state.supervisor.lock().await.take().unwrap();
        tokio::time::timeout(Duration::from_secs(3), supervisor)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let admin = client.database("admin");
        let before_update = if let Some(fault) = &readback_fault {
            // The driver runs the synchronous commit handler before returning
            // to the store. Fault its first majority read after that commit.
            fault.armed.store(true, Ordering::Release);
            None
        } else {
            let armed = admin
                .run_command(doc! {
                    "configureFailPoint": "failCommand",
                    "mode": {"times": 1_i32},
                    "data": {
                        "failCommands": ["update"],
                        "appName": &name,
                        "namespace": format!("{name}.cma_agent_manager_members"),
                        "errorCode": BAD_VALUE,
                    },
                })
                .await
                .unwrap();
            Some(failpoint_count(&armed))
        };
        let drain = manager.drain();
        tokio::pin!(drain);
        let early_result = tokio::select! {
            result = &mut drain => Some(result),
            _ = receiver.entered.notified() => None,
        };
        let cleared = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        let armed_at = match readback_fault {
            Some(fault) => *fault
                .count_before_read
                .get()
                .expect("MongoDB must acknowledge the withdrawal commit"),
            None => before_update.expect("the member update fault must be armed"),
        };
        assert_eq!(failpoint_count(&cleared) - armed_at, 1);
        let result = match early_result {
            Some(result) => result,
            None => {
                // The receiver is blocked here, so the updated membership
                // must already be durable while this exact owner still holds custody.
                let membership = manager.coordinator.store.membership().await.unwrap();
                let member = membership
                    .members
                    .iter()
                    .find(|member| member.instance_id == authority.token.instance_id)
                    .unwrap();
                assert!(member.draining && member.is_live(membership.now_ms));
                assert_eq!(
                    manager
                        .coordinator
                        .store
                        .owner(&authority.token.agent_id)
                        .await
                        .unwrap()
                        .unwrap()
                        .token,
                    authority.token,
                );
                receiver.resume.notify_one();
                drain.await
            }
        };
        assert_eq!(result.is_ok(), expect_draining, "{result:?}");
        assert_eq!(
            receiver.calls.load(Ordering::Acquire),
            usize::from(expect_draining)
        );
        let owner = manager
            .coordinator
            .store
            .owner(&authority.token.agent_id)
            .await
            .unwrap();
        if expect_draining {
            assert!(owner.is_none());
        } else {
            assert_eq!(owner.unwrap().token, authority.token);
        }
        let membership = manager.coordinator.store.membership().await.unwrap();
        let exact = membership
            .members
            .iter()
            .find(|member| member.instance_id == authority.token.instance_id)
            .unwrap();
        assert_eq!(exact.draining, expect_draining);
        client.database(&name).drop().await.unwrap();
    }
}

#[cfg(unix)]
const SIGTERM_READY: &str = "DRAIN_SIGNAL_HANDLER_READY";

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires disposable Mongo replica set via CHRONO_TEST_MONGODB_URI"]
async fn sigterm_publishes_draining_before_handoff_and_exits_within_25s() {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::process::Command;

    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "agent_manager::drain::drain_sigterm_child",
            "--nocapture",
        ])
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap()).lines();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let line = output.next_line().await.unwrap();
            let Some(line) = line else {
                panic!("drain child exited before installing SIGTERM handling");
            };
            if line.ends_with(SIGTERM_READY) {
                break;
            }
        }
    })
    .await
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(25);
    let status = tokio::time::timeout_at(deadline, async {
        assert!(Command::new("kill")
            .arg("-TERM")
            .arg(child.id().unwrap().to_string())
            .status()
            .await
            .unwrap()
            .success());
        child.wait().await.unwrap()
    })
    .await
    .expect("drain child did not exit within 25s of SIGTERM");
    assert!(status.success(), "{status}");
}

#[cfg(unix)]
pub(super) async fn run_sigterm_child() {
    let (client, name, manager, authority, receiver) = fixture(
        false,
        false,
        MaintenancePolicy::ContainFailures,
        "CHRONO_TEST_MONGODB_URI",
        None,
    )
    .await;
    use tokio::signal::unix::{signal, SignalKind};
    let mut terminate = signal(SignalKind::terminate()).unwrap();
    println!("{SIGTERM_READY}");
    assert!(terminate.recv().await.is_some());
    let process_until = Instant::now() + Duration::from_secs(25);
    let drain = manager.drain_contained(DrainCause::Shutdown, process_until);
    tokio::pin!(drain);
    tokio::select! {
        () = receiver.entered.notified() => {}
        outcome = &mut drain => panic!("drain finished before receiver handoff: {outcome:?}"),
    }
    let membership = manager.coordinator.store.membership().await.unwrap();
    let exact = membership
        .members
        .iter()
        .find(|member| member.instance_id == authority.token.instance_id)
        .unwrap();
    assert!(exact.draining);
    assert!(!exact.can_claim(membership.now_ms));
    receiver.resume.notify_one();
    drain.await.unwrap();
    assert!(manager
        .coordinator
        .store
        .owner(&authority.token.agent_id)
        .await
        .unwrap()
        .is_none());
    client.database(&name).drop().await.unwrap();
}
