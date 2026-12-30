use super::*;
use crate::store::sandbox_maintenance::mongo_integration_tests::fixture as seed_sandbox_and_agent;
use layer2_core::agent_ownership::Authority;
use layer3_adapter::owner_protocol::{ReceiverRevocation, TransportAuthority};
use mongodb::{
    bson::{doc, Bson},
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
) -> (
    mongodb::Client,
    String,
    Arc<AgentManager>,
    Arc<Authority>,
    Arc<Receiver>,
) {
    let uri = std::env::var(uri_variable).expect("test requires a disposable Mongo replica set");
    let name = format!("cma_manager_drain_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.retry_reads = Some(false);
    options.retry_writes = Some(false);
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
    assert!(manager.supervisor.lock().await.is_none());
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
    let task = manager.supervisor.lock().await.as_ref().unwrap().id();
    manager.activate().await.unwrap();
    assert_eq!(manager.supervisor.lock().await.as_ref().unwrap().id(), task);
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
        let (client, name, manager, authority, receiver) =
            fixture(pacing, receiver_only, policy, "CHRONO_TEST_MONGODB_URI").await;
        let first = tokio::spawn({
            let manager = manager.clone();
            async move { manager.drain().await }
        });
        tokio::time::timeout(Duration::from_secs(3), receiver.entered.notified())
            .await
            .unwrap();
        let original_until = manager.drain_episode.get().unwrap().until;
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
        assert_eq!(manager.drain_episode.get().unwrap().until, original_until);
        assert_eq!(receiver.calls.load(Ordering::Acquire), 2);
        assert!(manager.supervisor.lock().await.is_none());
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
    )
    .await;
    // The actual supervisor's result is observed independently of the failure
    // watch. Simulate a fatal return racing the start of shutdown.
    let supervisor = manager.supervisor.lock().await.take().unwrap();
    supervisor.abort();
    assert!(supervisor.await.unwrap_err().is_cancelled());
    *manager.supervisor.lock().await = Some(tokio::spawn(async { Err(()) }));
    let first = tokio::spawn({
        let manager = manager.clone();
        async move { manager.drain().await }
    });
    tokio::time::timeout(Duration::from_secs(3), receiver.entered.notified())
        .await
        .unwrap();
    assert!(manager.supervisor.lock().await.is_none());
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
    assert!(manager.supervisor.lock().await.is_none());
    assert_eq!(manager.drain().await.unwrap_err(), error);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn drain_uses_durable_readback_and_retains_custody_if_withdrawal_failed() {
    const URI: &str = "CHRONO_TEST_MONGODB_FAILPOINT_URI";
    // BadValue fails a staged write without a transient retry. A write concern
    // error reports an uncertain result after the server has run the commit.
    // Keep the latter armed for the same-transaction commit retries.
    for (command, mode, fault, expect_draining) in [
        (
            "update",
            Bson::Document(doc! {"times": 1_i32}),
            doc! {"errorCode": 2_i32},
            false,
        ),
        (
            "commitTransaction",
            Bson::String("alwaysOn".into()),
            doc! {
                "writeConcernError": {"code": 64_i32, "errmsg": "fixture commit acknowledgement"},
                "errorLabels": ["UnknownTransactionCommitResult"],
            },
            true,
        ),
    ] {
        let (client, name, manager, authority, receiver) =
            fixture(false, false, MaintenancePolicy::ContainFailures, URI).await;
        manager.stop_admission();
        let admin = client.database("admin");
        let mut data = doc! {"failCommands": [command], "appName": &name};
        if command == "update" {
            data.insert("namespace", format!("{name}.cma_agent_manager_members"));
        }
        data.extend(fault);
        let armed = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": mode, "data": data})
            .await
            .unwrap();
        let drain = manager.drain();
        tokio::pin!(drain);
        let early_result = tokio::select! {
            result = &mut drain => Some(result),
            _ = receiver.entered.notified() => None,
        };
        // Once receiver cleanup begins, durable placement withdrawal was
        // confirmed. Clear the commit fault before allowing lease release.
        let cleared = admin
            .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
            .await
            .unwrap();
        let result = match early_result {
            Some(result) => result,
            None => {
                receiver.resume.notify_one();
                drain.await
            }
        };
        let count = |reply: &mongodb::bson::Document| {
            reply
                .get_i64("count")
                .or_else(|_| reply.get_i32("count").map(i64::from))
                .unwrap()
        };
        assert!(
            count(&cleared) > count(&armed),
            "fixture must fault {command}"
        );
        assert_eq!(result.is_ok(), expect_draining, "{result:?}");
        assert_eq!(
            receiver.calls.load(Ordering::Acquire),
            usize::from(expect_draining)
        );
        assert_eq!(
            manager
                .coordinator
                .store
                .owner(&authority.token.agent_id)
                .await
                .unwrap()
                .is_none(),
            expect_draining
        );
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
