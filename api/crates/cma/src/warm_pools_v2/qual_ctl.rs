//! Warm Pool v2 qualification control socket (`qualification-hooks` builds only).
//!
//! Serves only when `CHRONO_WPV2_QUAL_SOCKET` names an absolute socket path.
//! Each connection carries one command line and receives one JSON line:
//!
//! - `caps` → `{"max_hold_ms":180000,"max_arms":32}`
//! - `arm <point> <selector> [--hold-ms N] [--arm-id ID]` → `{"arm_id":ID}`
//! - `wait <arm_id> <timeout_s>` → `{"reached":bool,"pod":POD,"op_fence":N}`
//! - `replay <arm_id> <count>` → `{"replayed":n}` (FP1 re-drives Txn-1)
//! - `release <arm_id>` → `{"released":bool}`
//! - `alias <selector> <alias>...` → `{"aliased":n}`
//!
//! `cma --wpv2-qual-ctl <command>` relays one command from inside the pod, so a
//! client needs only `kubectl exec` and the image's own binary.
use std::collections::HashMap;
use std::io;
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cma_qualification::warm_pool::{
    global, ArmedWarmPool, WarmPoolArrival, WarmPoolRegistry, MAX_ARMS, MAX_HOLD, MAX_REACH_WINDOW,
};
use layer2_core::warm_pool::WarmPoolPoint;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::{timeout, Instant};

pub(crate) const SOCKET_ENV: &str = "CHRONO_WPV2_QUAL_SOCKET";
pub(crate) const RELAY_COMMAND: &str = "--wpv2-qual-ctl";
const MAX_LINE: usize = 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const REPLAY_BUDGET: Duration = Duration::from_secs(30);
/// A relayed `wait` may block for the whole reach window.
const RELAY_READ_TIMEOUT: Duration = Duration::from_secs(1_000);
const MAX_REPLAYS: u32 = 64;
const LOCK: &str = "warm pool qualification arms lock";

/// FP2 lives in Layer 3; this observer forwards it to the arm registry.
struct ClaimCreatedFailpoint;

#[async_trait::async_trait]
impl layer3_adapter::warm_pool_qualification::ClaimCreatedHook for ClaimCreatedFailpoint {
    async fn claim_created(&self, claim_key: &str, sandbox_id: &str, op_fence: u64) {
        global()
            .reach(
                WarmPoolPoint::ClaimAfterClaimCreate,
                &[claim_key, sandbox_id],
                Some(op_fence),
            )
            .await;
    }
}

/// Serve the control socket and install the FP2 observer when
/// `CHRONO_WPV2_QUAL_SOCKET` is set; otherwise do nothing.
pub(crate) fn spawn_from_env(stop: watch::Receiver<bool>) -> Option<JoinHandle<()>> {
    let path = PathBuf::from(std::env::var_os(SOCKET_ENV)?);
    let listener = match bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            tracing::error!(%error, path = %path.display(), "warm pool qualification socket refused");
            return None;
        }
    };
    if !layer3_adapter::warm_pool_qualification::install_claim_created_hook(Arc::new(
        ClaimCreatedFailpoint,
    )) {
        tracing::warn!("the warm pool FP2 observer was already installed");
    }
    let pod = std::env::var("HOSTNAME").unwrap_or_else(|_| "unknown".to_owned());
    tracing::warn!(path = %path.display(), "warm pool qualification failpoints are live");
    Some(tokio::spawn(serve(
        listener,
        Arc::new(Control::new(global(), pod)),
        stop,
    )))
}

fn bind(path: &Path) -> io::Result<UnixListener> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the socket path must be absolute",
        ));
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_socket() => std::fs::remove_file(path)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "the socket path names something else",
            ))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

async fn serve(listener: UnixListener, control: Arc<Control>, mut stop: watch::Receiver<bool>) {
    while !*stop.borrow() {
        tokio::select! {
            changed = stop.changed() => if changed.is_err() { break },
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => drop(tokio::spawn(connection(stream, control.clone()))),
                Err(error) => tracing::warn!(%error, "warm pool qualification accept failed"),
            },
        }
    }
}

async fn connection(stream: UnixStream, control: Arc<Control>) {
    let (read, mut write) = stream.into_split();
    let mut reader = BufReader::new(read.take(MAX_LINE as u64));
    let mut line = String::new();
    let received = timeout(IO_TIMEOUT, reader.read_line(&mut line)).await;
    let response = match received {
        Ok(Ok(count)) if count > 0 && line.ends_with('\n') => control.handle(line.trim()).await,
        _ => refusal("send one command line of at most 1024 bytes within 2 s"),
    };
    let mut body = response.to_string();
    body.push('\n');
    let _ = timeout(IO_TIMEOUT, write.write_all(body.as_bytes())).await;
}

/// `cma --wpv2-qual-ctl <command>`: relay one command to this pod's socket,
/// print its JSON answer and exit. Other arguments return untouched.
pub(crate) fn relay_if_requested(arguments: &[String]) {
    if arguments
        .first()
        .is_some_and(|command| command == RELAY_COMMAND)
    {
        std::process::exit(relay(&arguments[1..]));
    }
}

fn relay(command: &[String]) -> i32 {
    let Some(path) = std::env::var_os(SOCKET_ENV) else {
        eprintln!("{SOCKET_ENV} is not set in this process");
        return 2;
    };
    let line = command.join(" ");
    if command.is_empty() || line.len() >= MAX_LINE || line.contains('\n') {
        eprintln!("usage: cma {RELAY_COMMAND} caps | arm | wait | replay | release | alias ...");
        return 2;
    }
    match exchange(Path::new(&path), &line) {
        Ok(answer) => {
            println!("{}", answer.trim_end());
            0
        }
        Err(error) => {
            eprintln!("warm pool qualification socket: {error}");
            3
        }
    }
}

fn exchange(path: &Path, line: &str) -> io::Result<String> {
    let mut stream = std::os::unix::net::UnixStream::connect(path)?;
    stream.set_read_timeout(Some(RELAY_READ_TIMEOUT))?;
    std::io::Write::write_all(&mut stream, format!("{line}\n").as_bytes())?;
    let mut answer = String::new();
    std::io::Read::read_to_string(&mut stream, &mut answer)?;
    Ok(answer)
}

/// One member's arms, addressed by the client's arm id.
pub(crate) struct Control {
    registry: &'static WarmPoolRegistry,
    pod: String,
    arms: Mutex<HashMap<String, Arc<ArmedWarmPool>>>,
    next: AtomicU64,
}

impl Control {
    pub(crate) fn new(registry: &'static WarmPoolRegistry, pod: String) -> Self {
        Self {
            registry,
            pod,
            arms: Mutex::new(HashMap::new()),
            next: AtomicU64::new(0),
        }
    }

    pub(crate) async fn handle(&self, line: &str) -> Value {
        self.discard_retired();
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            ["caps"] => json!({
                "max_hold_ms": MAX_HOLD.as_secs() * 1_000,
                "max_arms": MAX_ARMS,
            }),
            ["arm", point, selector, options @ ..] => self.arm(point, selector, options),
            ["wait", arm_id, seconds] => self.wait(arm_id, seconds).await,
            ["replay", arm_id, count] => self.replay(arm_id, count).await,
            ["release", arm_id] => self.release(arm_id),
            ["alias", selector, aliases @ ..] if !aliases.is_empty() => {
                json!({ "aliased": self.registry.alias(selector, aliases) })
            }
            _ => refusal("unknown command"),
        }
    }

    fn arm(&self, point: &str, selector: &str, options: &[&str]) -> Value {
        let Some(point) = WarmPoolPoint::parse(point) else {
            return refusal("unknown failpoint");
        };
        let (hold, arm_id) = match arm_options(options) {
            Ok(parsed) => parsed,
            Err(reason) => return refusal(reason),
        };
        let mut arms = self.arms.lock().expect(LOCK);
        let arm_id = arm_id.unwrap_or_else(|| {
            let next = self.next.fetch_add(1, Ordering::Relaxed);
            format!("{}-{next}", self.pod)
        });
        if arms.contains_key(&arm_id) {
            return refusal("the arm id is already in use");
        }
        match self.registry.arm(point, selector, MAX_REACH_WINDOW, hold) {
            Ok(armed) => {
                arms.insert(arm_id.clone(), Arc::new(armed));
                json!({ "arm_id": arm_id })
            }
            Err(error) => refusal(&error.to_string()),
        }
    }

    async fn wait(&self, arm_id: &str, seconds: &str) -> Value {
        let Some(arm) = self.armed(arm_id) else {
            return refusal("unknown arm");
        };
        let Some(wait) = seconds_within(seconds, MAX_REACH_WINDOW) else {
            return refusal("the wait must be seconds within the reach window");
        };
        let arrival = arm.reached(Instant::now() + wait).await;
        self.arrival_view(&arm, arrival)
    }

    fn arrival_view(&self, arm: &ArmedWarmPool, arrival: Option<WarmPoolArrival>) -> Value {
        match arrival {
            Some(arrival) => json!({
                "reached": true,
                "pod": self.pod,
                "op_fence": arrival.op_fence,
                "point": arrival.point.as_str(),
                "selector": arm.selector(),
                "selectors": arrival.selectors,
            }),
            None => json!({ "reached": false, "pod": Value::Null, "op_fence": Value::Null }),
        }
    }

    async fn replay(&self, arm_id: &str, count: &str) -> Value {
        let Some(arm) = self.armed(arm_id) else {
            return refusal("unknown arm");
        };
        let Some(count) = count
            .parse::<u32>()
            .ok()
            .filter(|count| (1..=MAX_REPLAYS).contains(count))
        else {
            return refusal("the replay count must be 1 to 64");
        };
        let replayed = arm
            .replay(count, Instant::now() + REPLAY_BUDGET)
            .await
            .unwrap_or(0);
        json!({ "replayed": replayed })
    }

    fn release(&self, arm_id: &str) -> Value {
        let arm = self.arms.lock().expect(LOCK).remove(arm_id);
        json!({ "released": arm.is_some_and(|arm| arm.release()) })
    }

    fn armed(&self, arm_id: &str) -> Option<Arc<ArmedWarmPool>> {
        self.arms.lock().expect(LOCK).get(arm_id).cloned()
    }

    /// Forget arms whose reach window and hold are both over.
    fn discard_retired(&self) {
        let now = Instant::now();
        self.arms
            .lock()
            .expect(LOCK)
            .retain(|_, arm| arm.retire_at() > now);
    }
}

fn arm_options(options: &[&str]) -> Result<(Option<Duration>, Option<String>), &'static str> {
    let mut hold = None;
    let mut arm_id = None;
    for pair in options.chunks(2) {
        match pair {
            ["--hold-ms", millis] => {
                let millis: u64 = millis
                    .parse()
                    .map_err(|_| "--hold-ms takes whole milliseconds")?;
                hold = Some(Duration::from_millis(millis));
            }
            ["--arm-id", id] if valid_arm_id(id) => arm_id = Some((*id).to_owned()),
            _ => return Err("unknown or incomplete arm option"),
        }
    }
    Ok((hold, arm_id))
}

fn valid_arm_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn seconds_within(text: &str, limit: Duration) -> Option<Duration> {
    let seconds = text.parse::<f64>().ok()?;
    (0.0..=limit.as_secs_f64())
        .contains(&seconds)
        .then(|| Duration::from_secs_f64(seconds))
}

fn refusal(reason: &str) -> Value {
    json!({ "error": reason })
}

#[cfg(test)]
#[path = "qual_ctl_tests.rs"]
mod tests;
