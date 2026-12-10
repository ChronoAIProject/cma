use std::os::unix::process::CommandExt as _;
use std::process::Stdio;

use super::*;
use crate::writer_fence::{ManagedChild, ManagedSpawnPermit};

static SLOT_TEST_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct RunningSlot {
    child: tokio::process::Child,
    group: SlotProcessGroup,
    home: PathBuf,
    _managed: ManagedChild,
}

impl RunningSlot {
    async fn new(cgroup: Option<SlotCgroup>, detached: bool) -> Self {
        let home = std::env::temp_dir().join(format!("cma-slot-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&home).unwrap();
        let membership = cgroup
            .as_ref()
            .map(|group| group.entry_file().try_clone().unwrap());
        let writer =
            r#"printf '%s\n' "$$" > writer.pid; while :; do printf x >> marker; sleep 0.03; done"#;
        let mut command = tokio::process::Command::new("/bin/sh");
        command
            .args([
                "-c",
                if detached {
                    "setsid /bin/sh -c \"$1\" & wait"
                } else {
                    "nohup /bin/sh -c \"$1\" & wait"
                },
                "slot",
                writer,
            ])
            .current_dir(&home)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // SAFETY: the child uses setsid and at most one write before exec.
        unsafe {
            command.as_std_mut().pre_exec(move || {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                if let Some(fd) = &membership {
                    write_control(fd.as_raw_fd(), b"0")?;
                }
                Ok(())
            });
        }
        // The supervisor's adopted-child reaper must leave this direct child
        // available to the fixture's explicit wait.
        let spawn = ManagedSpawnPermit::begin();
        let child = command.spawn().unwrap();
        let managed = spawn.register(child.id());
        let root = i32::try_from(child.id().unwrap()).unwrap();
        let identity = capture_slot_leader(root).unwrap();
        let group = SlotProcessGroup::capture(identity, cgroup.map(Arc::new)).unwrap();
        Self {
            child,
            group,
            home,
            _managed: managed,
        }
    }

    async fn wait_for_writer(&self, detached: bool) -> i32 {
        let marker = self.home.join("marker");
        let writer = self.home.join("writer.pid");
        tokio::time::timeout(Duration::from_secs(2), async {
            while !marker.try_exists().unwrap() {
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("writer produced observable data");
        let writer: i32 = fs::read_to_string(writer).unwrap().trim().parse().unwrap();
        let record = read_process(writer).unwrap().unwrap();
        assert_eq!(record.session != self.group.root, detached);
        writer
    }

    async fn verify_finality(self, detached: bool) {
        self.verify_finality_with_siblings(detached, &[]).await;
    }

    async fn verify_finality_with_siblings(mut self, detached: bool, siblings: &[(i32, u64)]) {
        let marker = self.home.join("marker");
        let writer = self.wait_for_writer(detached).await;
        self.group.quiesce(siblings).await.unwrap();
        self.child.wait().await.unwrap();
        let count = self.group.live_members().unwrap().1.len();
        assert_eq!(count, 0);
        assert!(read_process(writer)
            .unwrap()
            .is_none_or(|record| !is_live(record)));
        let stopped = fs::read(&marker).unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(fs::read(marker).unwrap(), stopped);
        eprintln!(
            "slot_root={} writer_pid={writer} live_processes={count} retained_marker_bytes={}",
            self.group.root,
            stopped.len(),
        );
    }
}

impl Drop for RunningSlot {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_dir_all(&self.home) {
            eprintln!("remove test slot home: {error}");
        }
    }
}

#[tokio::test]
async fn v4_slot_stop_clears_nohup_child_and_keeps_home() {
    let _guard = SLOT_TEST_LOCK.lock().await;
    RunningSlot::new(None, false)
        .await
        .verify_finality(false)
        .await;
}

#[tokio::test]
async fn v4_slot_stop_clears_detached_session_without_cgroup() {
    let _guard = SLOT_TEST_LOCK.lock().await;
    RunningSlot::new(None, true)
        .await
        .verify_finality(true)
        .await;
}

#[tokio::test]
async fn v4_slot_stop_detached_session_preserves_sibling_slot() {
    let _guard = SLOT_TEST_LOCK.lock().await;
    let sibling = RunningSlot::new(None, true).await;
    let sibling_writer = sibling.wait_for_writer(true).await;
    let sibling_identity = sibling.group.identity();
    let sibling_marker = sibling.home.join("marker");

    RunningSlot::new(None, true)
        .await
        .verify_finality_with_siblings(true, &[sibling_identity])
        .await;

    assert!(read_process(sibling_identity.0)
        .unwrap()
        .is_some_and(is_live));
    assert!(read_process(sibling_writer).unwrap().is_some_and(is_live));
    let before = fs::read(&sibling_marker).unwrap().len();
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(fs::read(&sibling_marker).unwrap().len() > before);

    sibling.verify_finality(true).await;
}

#[tokio::test]
#[ignore = "requires a writable delegated Linux cgroup v2"]
async fn v4_slot_linux_cgroup_kills_detached_session() {
    let _guard = SLOT_TEST_LOCK.lock().await;
    let cgroup = SlotCgroup::create(&std::process::id().to_string(), "detached", "slot-open")
        .unwrap()
        .expect("the qualification fixture must provide a delegated cgroup");
    RunningSlot::new(Some(cgroup), true)
        .await
        .verify_finality(true)
        .await;
}
