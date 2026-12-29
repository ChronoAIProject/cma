use std::collections::BTreeMap;

use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};

use super::*;

/// A slot whose program leaves a writer in its own or a detached session,
/// started through the bridge and therefore under a slot custodian.
struct RunningSlot {
    bridge: Bridge,
    home: PathBuf,
}

impl RunningSlot {
    fn new(cgroup: Option<&SlotCgroup>, detached: bool) -> Self {
        let home = std::env::temp_dir().join(format!("cma-slot-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let writer =
            r#"printf '%s\n' "$$" > writer.pid; while :; do printf x >> marker; sleep 0.03; done"#;
        let program = if detached {
            "setsid /bin/sh -c \"$1\" & wait"
        } else {
            "nohup /bin/sh -c \"$1\" & wait"
        };
        let launch = AgentLaunch {
            operation_id: "a".repeat(64),
            request_sha256: "b".repeat(64),
            agent_id: AgentSlot::new("agent"),
            cwd: home.to_string_lossy().into_owned(),
            home: home.to_string_lossy().into_owned(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), program.into(), "slot".into(), writer.into()],
            env: BTreeMap::new(),
        };
        // The bridge clears the environment; the writer needs setsid and sleep.
        let path = BTreeMap::from([("PATH".to_string(), "/usr/bin:/bin".to_string())]);
        let entry = cgroup.map(SlotCgroup::entry_file);
        let bridge = Bridge::start_contained(&launch, &path, false, entry).unwrap();
        Self { bridge, home }
    }

    fn custodian(&self) -> (i32, u64) {
        self.bridge.writer_session_identity().unwrap()
    }

    async fn wait_for_writer(&self, detached: bool) -> (i32, u64) {
        let marker = self.home.join("marker");
        let writer = self.home.join("writer.pid");
        tokio::time::timeout(Duration::from_secs(5), async {
            while !marker.try_exists().unwrap() {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("writer produced observable data");
        let writer: i32 = fs::read_to_string(writer).unwrap().trim().parse().unwrap();
        let record = read_process(writer).unwrap().unwrap();
        assert_eq!(record.session != self.custodian().0, detached);
        (writer, record.started)
    }

    async fn verify_finality(self, detached: bool, cgroup: Option<&SlotCgroup>) {
        let marker = self.home.join("marker");
        let writer = self.wait_for_writer(detached).await;
        self.bridge.seal_slot_ingress().await;
        close_slot(&self.bridge, cgroup).await.unwrap();
        assert!(!alive(writer));
        assert!(!alive(self.custodian()));
        let stopped = fs::read(&marker).unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(fs::read(marker).unwrap(), stopped);
        assert!(self.home.is_dir());
    }
}

impl Drop for RunningSlot {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.home) {
            eprintln!("remove test slot home: {error}");
        }
    }
}

/// Whether the process observed at `started` still holds `pid`.
fn alive((pid, started): (i32, u64)) -> bool {
    read_process(pid)
        .unwrap()
        .is_some_and(|record| record.started == started && is_live(record))
}

#[tokio::test]
async fn v4_slot_stop_clears_nohup_child_and_keeps_home() {
    RunningSlot::new(None, false)
        .verify_finality(false, None)
        .await;
}

#[tokio::test]
async fn v4_slot_stop_clears_detached_session_without_cgroup() {
    RunningSlot::new(None, true)
        .verify_finality(true, None)
        .await;
}

#[tokio::test]
async fn v4_slot_stop_detached_session_preserves_sibling_slot() {
    let sibling = RunningSlot::new(None, true);
    let sibling_writer = sibling.wait_for_writer(true).await;
    let sibling_marker = sibling.home.join("marker");

    RunningSlot::new(None, true)
        .verify_finality(true, None)
        .await;

    assert!(alive(sibling.custodian()));
    assert!(alive(sibling_writer));
    let before = fs::read(&sibling_marker).unwrap().len();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(fs::read(&sibling_marker).unwrap().len() > before);

    sibling.verify_finality(true, None).await;
}

#[tokio::test]
#[ignore = "requires a writable delegated Linux cgroup v2"]
async fn v4_slot_linux_cgroup_kills_detached_session() {
    let cgroup = SlotCgroup::create(&std::process::id().to_string(), "detached", "slot-open")
        .unwrap()
        .expect("the qualification fixture must provide a delegated cgroup");
    RunningSlot::new(Some(&cgroup), true)
        .verify_finality(true, Some(&cgroup))
        .await;
}

/// Mutation: let `close_slot` judge a cgroup slot by the custodian's status
/// alone. The seal's cgroup kill ended the custodian with SIGKILL, so Stop
/// would then refuse a slot that is provably empty.
#[tokio::test]
#[ignore = "requires a writable delegated Linux cgroup v2"]
async fn v4_slot_cgroup_seal_then_stop_accepts_the_killed_custodian() {
    let cgroup = SlotCgroup::create(&std::process::id().to_string(), "sealed", "slot-open")
        .unwrap()
        .expect("the qualification fixture must provide a delegated cgroup");
    let slot = RunningSlot::new(Some(&cgroup), true);
    let writer = slot.wait_for_writer(true).await;
    let custodian = slot.custodian();
    cgroup.kill().unwrap();
    slot.bridge.seal_slot_ingress().await;
    let closed = close_slot(&slot.bridge, Some(&cgroup)).await;
    assert!(closed.is_ok(), "{closed:?}");
    assert!(!alive(writer));
    assert!(!alive(custodian));
}
