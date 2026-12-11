//! A real custodian under a real bridge. Each test names the single change
//! to the custodian that makes it fail.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use layer3_adapter::{AgentLaunch, AgentSlot};

use super::{alive, ended, identity, kill_exact, observe, orphan, start_time};
use crate::bridge::Bridge;
use crate::slot_custodian::EXIT_CLOSED;
use crate::writer_process::slot_process_group::close_slot;

/// One slot started through the bridge, so under its own custodian.
struct Slot {
    bridge: Bridge,
    home: PathBuf,
}

impl Slot {
    fn start(script: &str) -> Self {
        Self::start_with(script, BTreeMap::new())
    }

    fn start_with(script: &str, mut environment: BTreeMap<String, String>) -> Self {
        let home = std::env::temp_dir().join(format!("cma-custodian-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&home).unwrap();
        // The bridge clears the environment; the scripts need setsid and sleep.
        environment.insert("PATH".into(), "/usr/bin:/bin".into());
        let launch = AgentLaunch {
            operation_id: "a".repeat(64),
            request_sha256: "b".repeat(64),
            agent_id: AgentSlot::new("agent"),
            cwd: home.to_string_lossy().into_owned(),
            home: home.to_string_lossy().into_owned(),
            program: "/bin/sh".into(),
            args: vec!["-c".into(), script.into()],
            env: BTreeMap::new(),
        };
        let bridge = Bridge::start(&launch, &environment).unwrap();
        Self { bridge, home }
    }

    fn custodian(&self) -> (i32, u64) {
        self.bridge.writer_session_identity().unwrap()
    }

    async fn recorded(&self, name: &str) -> (i32, u64) {
        identity(&self.home.join(name)).await
    }

    /// Stop as the supervisor does in session containment.
    async fn stop(&self) {
        self.bridge.seal_slot_ingress().await;
        close_slot(&self.bridge, None).await.unwrap();
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// Mutation: drop `become_subreaper()` from the custodian. The orphan then
/// reparents outside the slot and survives a Stop that reports success.
#[tokio::test]
async fn slot_stop_kills_orphaned_detached_session() {
    let slot = Slot::start(&format!("{}exec cat", orphan("orphan", false)));
    let orphan = slot.recorded("orphan").await;
    let custodian = slot.custodian();
    // The orphan leads its own session, outside the slot's.
    assert_eq!(observe(orphan.0).unwrap().session, orphan.0);
    slot.stop().await;
    assert!(!alive(orphan));
    assert!(!alive(custodian));
}

/// Mutation: in `process::run`, return `EXIT_CLOSED` once the program has
/// been reaped instead of closing the tree.
#[tokio::test]
async fn slot_custodian_closes_tree_when_provider_exits_first() {
    let program = "while [ ! -e \"$HOME/go\" ]; do sleep 0.01; done";
    let slot = Slot::start(&format!("{}{program}", orphan("orphan", false)));
    let orphan = slot.recorded("orphan").await;
    let custodian = slot.custodian();
    std::fs::write(slot.home.join("go"), b"").unwrap();
    let status = tokio::time::timeout(Duration::from_secs(5), slot.bridge.wait_exit_status())
        .await
        .expect("the custodian ends after its program")
        .unwrap();
    assert_eq!(status.code(), Some(EXIT_CLOSED));
    assert!(!alive(orphan));
    assert!(!alive(custodian));
}

/// Mutation: seed `tree::subtree` with the custodian's parent instead of the
/// custodian. Stop then terminates the other slot, the desktop and the
/// daemon beside its own tree.
#[tokio::test]
async fn slot_stop_preserves_sibling_desktop_and_sandbox_daemon() {
    let sibling = Slot::start(&format!("{}exec cat", orphan("orphan", true)));
    let sibling_orphan = sibling.recorded("orphan").await;
    // A desktop session and a Sandbox daemon the supervisor started itself.
    let mut desktop_child = std::process::Command::new("setsid")
        .args(["sleep", "600"])
        .spawn()
        .unwrap();
    let desktop_pid = i32::try_from(desktop_child.id()).unwrap();
    let desktop = (desktop_pid, start_time(desktop_pid).unwrap());
    let daemon_home = sibling.home.join("daemon");
    std::fs::create_dir(&daemon_home).unwrap();
    let started = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(orphan("orphan", false))
        .env("HOME", &daemon_home)
        .status()
        .unwrap();
    assert!(started.success());
    let daemon = identity(&daemon_home.join("orphan")).await;

    let slot = Slot::start(&format!("{}exec cat", orphan("orphan", false)));
    let orphan = slot.recorded("orphan").await;
    let stopping = Instant::now();
    slot.stop().await;
    // The sibling's orphan ignores SIGTERM; Stop neither signals nor waits
    // for it.
    assert!(stopping.elapsed() < Duration::from_secs(2));
    assert!(!alive(orphan));
    for survivor in [sibling.custodian(), sibling_orphan, desktop, daemon] {
        assert!(alive(survivor), "{survivor:?} ended with another slot");
    }

    sibling.stop().await;
    assert!(!alive(sibling_orphan));
    desktop_child.kill().unwrap();
    desktop_child.wait().unwrap();
    assert!(kill_exact(daemon));
}

/// Each generation ignores SIGTERM, starts the next and exits, so the next
/// one is adopted by the custodian between any snapshot and its signal.
const CHAIN: &str = r#"cat > "$HOME/chain.sh" <<'EOF'
trap '' TERM
echo "$$" >> "$HOME/chain.pids"
sleep 0.01
/bin/sh "$0" </dev/null >/dev/null 2>&1 &
EOF
/bin/sh "$HOME/chain.sh" </dev/null >/dev/null 2>&1 &
exec cat
"#;

/// Live processes, by PID and start time, whose environment holds `entry`.
fn holders(entry: &str) -> Vec<(i32, u64)> {
    crate::writer_process::process_table()
        .unwrap()
        .into_iter()
        .filter(|(pid, _)| environment_holds(*pid, entry.as_bytes()))
        .filter_map(|(pid, _)| start_time(pid).map(|started| (pid, started)))
        .collect()
}

fn environment_holds(pid: i32, entry: &[u8]) -> bool {
    std::fs::read(format!("/proc/{pid}/environ"))
        .is_ok_and(|environ| environ.split(|&byte| byte == 0).any(|item| item == entry))
}

/// Mutation: in `tree::close`, return `EXIT_CLOSED` when the grace period
/// ends instead of starting the kill rounds. The repetition of those rounds
/// is pinned on a fake table by `close_repeats_kill_rounds_until_no_child_remains`.
#[tokio::test]
async fn slot_stop_drains_fork_chain() {
    let token = uuid::Uuid::new_v4().to_string();
    let entry = format!("CMA_TEST_CHAIN={token}");
    let environment = BTreeMap::from([("CMA_TEST_CHAIN".to_string(), token)]);
    let slot = Slot::start_with(CHAIN, environment);
    let pids = slot.home.join("chain.pids");
    tokio::time::timeout(Duration::from_secs(5), async {
        while std::fs::read_to_string(&pids).map_or(0, |text| text.lines().count()) < 5 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the chain started several generations");
    assert!(!holders(&entry).is_empty());
    slot.stop().await;
    let remaining = holders(&entry);
    assert!(remaining.is_empty(), "{remaining:?}");
}

/// Mutation: drop `detach_stdio()` from the custodian. It then holds the
/// read end of the input pipe while it closes, and input is accepted for
/// nobody.
#[tokio::test]
async fn slot_input_fails_once_the_program_has_exited() {
    let program = "echo \"$$\" > \"$HOME/program\"; read -r line";
    let slot = Slot::start(&format!("{}{program}", orphan("orphan", true)));
    let orphan = slot.recorded("orphan").await;
    let program = slot.recorded("program").await;
    assert!(slot.bridge.send(b"exit".to_vec()).await);
    assert!(ended(program).await);
    let refused = Instant::now() + Duration::from_millis(300);
    while slot.bridge.send(b"lost".to_vec()).await {
        assert!(Instant::now() < refused, "input accepted after the program exited");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The orphan ignores SIGTERM, so the custodian is still in its grace
    // period: the refusal did not wait for it.
    assert!(alive(slot.custodian()));
    let status = tokio::time::timeout(Duration::from_secs(5), slot.bridge.wait_exit_status())
        .await
        .expect("the custodian kills the orphan after its grace period")
        .unwrap();
    assert_eq!(status.code(), Some(EXIT_CLOSED));
    assert!(!alive(orphan));
}

/// Mutation: make the running loop reap only the program, with
/// `waitpid(program, ...)`, instead of every child. Exited orphans then stay
/// zombies until Stop.
#[tokio::test]
async fn slot_custodian_reaps_orphans_while_the_program_runs() {
    let program = r#"i=0
while [ "$i" -lt 40 ]; do
  ( setsid /bin/true </dev/null >/dev/null 2>&1 & )
  i=$((i + 1))
done
echo done > "$HOME/spawned"
exec cat
"#;
    let slot = Slot::start(program);
    let spawned = slot.home.join("spawned");
    let custodian = slot.custodian();
    let zombies = || {
        crate::writer_process::process_table()
            .unwrap()
            .values()
            .filter(|record| record.parent == custodian.0 && record.state == 'Z')
            .count()
    };
    let settled = tokio::time::timeout(Duration::from_secs(5), async {
        while !spawned.exists() || zombies() > 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "{} zombies remain", zombies());
    assert!(alive(custodian));
    slot.stop().await;
    assert!(!alive(custodian));
}
