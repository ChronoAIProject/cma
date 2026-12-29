use cma_runtime_wire::agent::{AgentLaunch, AgentSlot};
use cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError;
use cma_runtime_wire::ConversationId;
use layer3_adapter::agent_capacity_recovery::{
    CapacityRecoveryConfirmation, CapacityRecoveryNativeProof, CapacityRecoveryRequest,
};
use std::collections::BTreeMap;
use std::fs::File;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Mutex};

#[path = "bridge_custody.rs"]
mod custody;
#[cfg(all(test, target_os = "linux"))]
pub(crate) use custody::refuse_unpinned;
#[path = "bridge_observation.rs"]
mod observation;
#[cfg(test)]
use observation::publish_native as publish;
#[path = "bridge_open_diagnostics.rs"]
mod open_diagnostics;
use open_diagnostics::OpenDiagnostics;
#[path = "bridge_recovery.rs"]
mod recovery;
#[path = "bridge_output.rs"]
mod retained_output;
pub(crate) use retained_output::OutputRetention;
#[path = "bridge_input.rs"]
mod input;
use input::BridgeInput;
#[path = "bridge_stale_turn.rs"]
mod stale_turn;
pub(crate) use stale_turn::FLAG as STALE_TURN_SEAL_FLAG;

const BUFFER_BYTES: usize = 8 * 1024 * 1024;
const INPUT_BUFFER: usize = 256;
pub(crate) const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
#[cfg(test)]
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(all(test, unix))]
const CLOSE_POLL: Duration = Duration::from_millis(10);
const CAPACITY_RECOVERY_LEASE: Duration = Duration::from_secs(30);
const OUTPUT_UNSELECTED: u8 = 0;
const OUTPUT_LEGACY: u8 = 1;
const OUTPUT_ACKNOWLEDGED: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Outbound {
    Frame(Vec<u8>),
    Gap { frames: usize },
}

pub(crate) enum StartupConversation<'a> {
    New,
    Load(&'a ConversationId),
}

#[derive(Default)]
struct Pending {
    held: std::collections::VecDeque<Outbound>,
    bytes: usize,
    dropped: usize,
}

impl Pending {
    fn push(&mut self, frame: Vec<u8>) {
        self.bytes = self.bytes.saturating_add(frame.len());
        self.held.push_back(Outbound::Frame(frame));
        while self.bytes > BUFFER_BYTES {
            match self.held.pop_front() {
                Some(Outbound::Frame(bytes)) => {
                    self.bytes = self.bytes.saturating_sub(bytes.len());
                    self.dropped = self.dropped.saturating_add(1);
                }
                Some(Outbound::Gap { frames }) => {
                    self.dropped = self.dropped.saturating_add(frames);
                }
                None => break,
            }
        }
        self.record_gap();
    }

    fn gap(&mut self) {
        self.dropped = self.dropped.saturating_add(1);
        self.record_gap();
    }

    fn record_gap(&mut self) {
        if self.dropped > 0 {
            self.held.push_front(Outbound::Gap {
                frames: std::mem::take(&mut self.dropped),
            });
        }
    }

    fn drain(&mut self) -> Vec<Outbound> {
        self.bytes = 0;
        self.held.drain(..).collect()
    }
}

pub(crate) struct Bridge {
    input: mpsc::Sender<BridgeInput>,
    #[cfg(any(test, target_os = "linux"))]
    writer: Mutex<Option<tokio::task::JoinHandle<()>>>,
    output: tokio::sync::broadcast::Sender<Outbound>,
    pending: Arc<Mutex<Pending>>,
    pub(crate) retained_output: Arc<OutputRetention>,
    output_mode: AtomicU8,
    reader: tokio::task::AbortHandle,
    reaped: tokio::sync::watch::Receiver<Option<Result<std::process::ExitStatus, String>>>,
    #[cfg(test)]
    writer_session_root: Option<i32>,
    #[cfg(target_os = "linux")]
    writer_session_identity: Option<(i32, u64)>,
    #[cfg(target_os = "linux")]
    custodian: Option<crate::slot_custodian::CustodianHandle>,
    observation: Option<Arc<Mutex<observation::NativeObservation>>>,
    startup: Arc<observation::Startup>,
    launch_operation_id: String,
    slot: AgentSlot,
    capacity_recovery: Mutex<recovery::LeaseState>,
    stale_turn: Option<Arc<Mutex<Option<stale_turn::Stop>>>>,
}

impl Bridge {
    #[cfg(test)]
    pub(crate) fn start(
        launch: &AgentLaunch,
        environment: &BTreeMap<String, String>,
    ) -> std::io::Result<Self> {
        Self::start_with_recovery(launch, environment, false)
    }

    #[cfg(test)]
    pub(crate) fn start_with_recovery(
        launch: &AgentLaunch,
        environment: &BTreeMap<String, String>,
        recovery_enabled: bool,
    ) -> std::io::Result<Self> {
        Self::start_contained(launch, environment, recovery_enabled, None)
    }

    /// The slot owner supplies the opened cgroup.procs of its verified
    /// delegated cgroup, or chooses the process-session fallback with None.
    #[cfg(test)]
    pub(crate) fn start_contained(
        launch: &AgentLaunch,
        environment: &BTreeMap<String, String>,
        recovery_enabled: bool,
        cgroup_procs: Option<&File>,
    ) -> std::io::Result<Self> {
        Self::start_contained_in(
            launch,
            std::path::Path::new(&launch.cwd),
            environment,
            recovery_enabled,
            cgroup_procs,
        )
    }

    pub(crate) fn start_contained_in(
        launch: &AgentLaunch,
        spawn_dir: &std::path::Path,
        environment: &BTreeMap<String, String>,
        recovery_enabled: bool,
        cgroup_procs: Option<&File>,
    ) -> std::io::Result<Self> {
        let spawn = crate::writer_fence::ManagedSpawnPermit::begin();
        let spawn_started = Instant::now();
        let mut child = observation::spawn_process(launch, spawn_dir, environment, cgroup_procs)?;
        #[cfg(any(test, target_os = "linux"))]
        let writer_session_root = child.id().and_then(|pid| i32::try_from(pid).ok());
        // Capture the session before the reaper can release the child's PID.
        #[cfg(target_os = "linux")]
        let writer_session_identity = writer_session_root
            .and_then(crate::writer_process::slot_process_group::capture_slot_leader);
        // Pin the custodian while the spawn gate keeps its PID unreaped. A
        // slot that could not later be closed through its custodian is refused.
        #[cfg(target_os = "linux")]
        let custodian = match writer_session_root.map(crate::slot_custodian::CustodianHandle::open)
        {
            Some(Ok(custodian)) => Some(custodian),
            Some(Err(error)) => return Err(custody::refuse_unpinned(&mut child, error)),
            None => None,
        };
        let spawn_elapsed = spawn_started.elapsed();
        let managed = spawn.register(child.id());
        let open_diagnostics = Arc::new(OpenDiagnostics::new(launch.agent_id.as_str()));
        open_diagnostics.process_spawned(spawn_elapsed);
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("bridge stdin was not piped"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| std::io::Error::other("bridge stdout was not piped"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| std::io::Error::other("bridge stderr was not piped"))?;
        let (input, input_rx) = mpsc::channel(INPUT_BUFFER);
        let (output, _) = tokio::sync::broadcast::channel(INPUT_BUFFER);
        let pending = Arc::new(Mutex::new(Pending::default()));
        let retained_output = Arc::new(OutputRetention::default());
        let (reap_result, reaped) = tokio::sync::watch::channel(None);
        let stale_turn = environment
            .get(stale_turn::FLAG)
            .is_some_and(|value| value == "1")
            .then(|| Arc::new(Mutex::new(None)));
        let observation = (recovery_enabled || stale_turn.is_some())
            .then(|| Arc::new(Mutex::new(observation::NativeObservation::default())));
        let startup = Arc::new(observation::Startup::default());
        let writer =
            input::spawn_writer_with_diagnostics(stdin, input_rx, Some(open_diagnostics.clone()));
        #[cfg(not(any(test, target_os = "linux")))]
        drop(writer);
        let reader = observation::spawn_reader(
            stdout,
            output.clone(),
            Arc::clone(&pending),
            Arc::clone(&retained_output),
            observation::OutputObserver {
                native: observation.clone(),
                stale_turn: stale_turn.clone(),
                diagnostics: open_diagnostics.clone(),
                startup: startup.clone(),
                input: input.clone(),
            },
        );
        observation::spawn_diagnostics(stderr, open_diagnostics);
        observation::spawn_reaper(child, managed, reap_result);
        tracing::info!(agent = %launch.agent_id.as_str(), program = %launch.program, "agent bridge started");
        Ok(Self {
            input,
            #[cfg(any(test, target_os = "linux"))]
            writer: Mutex::new(Some(writer)),
            output,
            pending,
            retained_output,
            output_mode: AtomicU8::new(OUTPUT_UNSELECTED),
            reader,
            reaped,
            #[cfg(test)]
            writer_session_root,
            #[cfg(target_os = "linux")]
            writer_session_identity,
            #[cfg(target_os = "linux")]
            custodian,
            observation,
            startup,
            launch_operation_id: launch.operation_id.clone(),
            slot: launch.agent_id.clone(),
            capacity_recovery: Mutex::new(recovery::LeaseState::default()),
            stale_turn,
        })
    }

    #[cfg(test)]
    pub(crate) async fn send(&self, frame: Vec<u8>) -> bool {
        self.send_input(frame, None).await
    }

    pub(crate) async fn send_owned(
        &self,
        frame: Vec<u8>,
        authority: crate::manager_ownership::OwnerSession,
    ) -> bool {
        self.send_input(frame, Some(authority)).await
    }

    async fn send_input(
        &self,
        frame: Vec<u8>,
        authority: Option<crate::manager_ownership::OwnerSession>,
    ) -> bool {
        if frame.len() > MAX_FRAME_BYTES || stale_turn::is_untrusted_stop(&frame) {
            return false;
        }
        if let Some(authority) = &authority {
            if authority.permit().await.is_err() {
                return false;
            }
        }
        if let Some(observation) = &self.observation {
            if !observation.lock().await.input(&frame) {
                return false;
            }
        }
        if self
            .input
            .send(BridgeInput {
                frame,
                authority,
                stop: None,
            })
            .await
            .is_err()
        {
            if let Some(observation) = &self.observation {
                observation.lock().await.invalidate();
            }
            return false;
        }
        true
    }

    /// Legacy recording has no durable cursor. Never replay that history into a
    /// later reliable attachment, or let a downgrade bypass an established cursor.
    pub(crate) fn select_output_acknowledgement(&self, requested: bool) -> Result<bool, ()> {
        let selected = if requested {
            OUTPUT_ACKNOWLEDGED
        } else {
            OUTPUT_LEGACY
        };
        let mode = match self.output_mode.compare_exchange(
            OUTPUT_UNSELECTED,
            selected,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => selected,
            Err(mode) => mode,
        };
        match mode {
            OUTPUT_LEGACY => {
                self.retained_output.select_legacy();
                Ok(false)
            }
            OUTPUT_ACKNOWLEDGED if requested => Ok(true),
            _ => Err(()),
        }
    }

    pub(crate) fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Outbound> {
        self.output.subscribe()
    }

    pub(crate) async fn backlog(&self) -> Vec<Outbound> {
        self.pending.lock().await.drain()
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.reaped.borrow().is_some() || self.reaped.has_changed().is_err()
    }

    #[cfg(test)]
    pub(crate) fn writer_session_root(&self) -> Option<i32> {
        self.writer_session_root
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn writer_session_identity(&self) -> Option<(i32, u64)> {
        self.writer_session_identity
    }

    pub(crate) async fn ended(&self) {
        let _ = self.wait_reaped().await;
    }

    pub(crate) async fn wait_reaped(&self) -> Result<(), String> {
        self.wait_exit_status().await.map(|_status| ())
    }

    /// Cancel the writer so no queued input can reach a closing slot.
    #[cfg(any(test, target_os = "linux"))]
    pub(crate) async fn seal_slot_ingress(&self) {
        let mut writer = self.writer.lock().await;
        if let Some(task) = writer.as_mut() {
            task.abort();
            if let Err(error) = task.await {
                if !error.is_cancelled() {
                    tracing::warn!(%error, "agent bridge writer failed");
                }
            }
            *writer = None;
        }
    }

    #[cfg(test)]
    pub(crate) async fn terminate(&self) -> Result<(), String> {
        self.seal_slot_ingress().await;
        terminate_process_session(self.writer_session_root, self).await
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // Attached readers keep the Bridge alive to drain final output after
        // process exit. Once the supervisor and every attachment release it,
        // a full journal has no possible consumer and its waiter must end.
        self.reader.abort();
    }
}

#[cfg(all(test, unix))]
async fn terminate_process_session(session: Option<i32>, _bridge: &Bridge) -> Result<(), String> {
    let Some(session) = session else {
        return Err("agent process has no process-session identifier".into());
    };
    if signal_session_and_wait(session, libc::SIGTERM).await? {
        return Ok(());
    }
    if signal_session_and_wait(session, libc::SIGKILL).await? {
        Ok(())
    } else {
        Err("agent process session did not terminate".into())
    }
}

#[cfg(all(test, unix))]
async fn wait_until_gone(session: i32) -> bool {
    tokio::time::timeout(CLOSE_TIMEOUT, async {
        while session_exists(session) {
            tokio::time::sleep(CLOSE_POLL).await;
        }
    })
    .await
    .is_ok()
}

#[cfg(all(test, unix))]
async fn signal_session_and_wait(session: i32, signal: i32) -> Result<bool, String> {
    if unsafe { libc::kill(-session, signal) } == 0 {
        return Ok(wait_until_gone(session).await);
    }
    let error = std::io::Error::last_os_error();
    match error.raw_os_error() {
        Some(libc::ESRCH) => Ok(wait_until_gone(session).await),
        // macOS can return EPERM for a group containing only an unreaped child.
        #[cfg(target_os = "macos")]
        Some(libc::EPERM) if wait_until_gone(session).await => Ok(true),
        _ => Err(format!("signal agent process session {session}: {error}")),
    }
}

#[cfg(all(test, unix))]
fn session_exists(session: i32) -> bool {
    if unsafe { libc::kill(-session, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH)
}

#[cfg(all(test, target_os = "macos"))]
#[tokio::test]
async fn fixture_teardown_waits_for_an_exited_process_group_to_be_reaped() {
    use std::os::unix::process::CommandExt as _;

    let mut child = std::process::Command::new("/usr/bin/true")
        .process_group(0)
        .spawn()
        .unwrap();
    let session = i32::try_from(child.id()).unwrap();
    let mut status = std::mem::MaybeUninit::uninit();
    let exited = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id(),
            status.as_mut_ptr(),
            libc::WEXITED | libc::WNOWAIT,
        )
    };
    assert_eq!(exited, 0, "{}", std::io::Error::last_os_error());

    let (gone, status) = tokio::join!(
        biased;
        signal_session_and_wait(session, libc::SIGTERM),
        async { child.wait().unwrap() },
    );
    assert!(status.success());
    assert!(gone.unwrap());
}

#[cfg(all(test, not(unix)))]
async fn terminate_process_session(_session: Option<i32>, bridge: &Bridge) -> Result<(), String> {
    if bridge.is_ended() {
        return Ok(());
    }
    tokio::time::timeout(CLOSE_TIMEOUT, bridge.ended())
        .await
        .map_err(|_| "agent process did not terminate".to_string())
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
