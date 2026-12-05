//! Warm Pool v2 qualification control socket (`qualification-hooks` builds only).
//!
//! Serves only when `CHRONO_WPV2_QUAL_SOCKET` names an absolute socket path.
//! Each connection carries one command line and receives one JSON line:
//!
//! - `caps` → `{"max_hold_ms":180000,"max_arms":32}`
//! - `arm <point> <selector> [--hold-ms N] [--arm-id ID]` → `{"arm_id":ID}`
//! - `wait <arm_id> <timeout_s>` → `{"reached":bool,"arm_id","member",HOLDER...}`
//! - `replay <arm_id> <count>` → `{"replayed":n}` (FP1 re-drives Txn-1)
//! - `release <arm_id>` → `{"released":bool,"release_cause","reached","arm_id","member",HOLDER...,RESUME...}`
//! - `alias <selector> <alias>...` → `{"aliased":n}`
//! - `record-reconcile-stale <arm_id>` → `{"recorded",...}` once per released FP5 arm ([`stale`])
//!
//! `member` names the answering Agent Manager process: `pod`, `pod_uid` (from
//! `CHRONO_AM_POD_UID`) and a per-process `incarnation`, the same identity its
//! committed-edge evidence events carry. Arms are per process,
//! so a held operation's holder is always the answering member, and a release
//! reply always carries the member's `pod`, `pod_uid` and `incarnation` at top
//! level. HOLDER fields are `pod`, `pod_uid`, `incarnation`, `point`,
//! `selector`, `selectors`, `op_id`, `op_fence`, `claim_name`, `claim_uid`,
//! `sandbox_id`, `pool_id`, `hold_ms`, `reached_at_ms`, `reached_mono_ms` and the scheduled
//! `release_at_ms`; an unreached wait reports `pod` and `op_fence` as null.
//! `op_id` and `op_fence` are the operation and fence its claim lease and debt
//! record, and `claim_name` is the lease's provider Claim name, at FP1, FP2,
//! FP3 and FP4 alike. `claim_uid` is the verified Claim's UID at FP2 and FP3.
//! Identities a boundary does not have are null. RESUME fields are
//! what the holder measured when it resumed: `resumed_at_ms`,
//! `resumed_mono_ms`, `held_ms`, and `released_at_ms` and `released_mono_ms`
//! only when this release resumed it. `released` is true only then: the arm
//! issued it before the hold's deadline, however late the holder observed it.
//! `release_cause` is `released`, `hold_expired` (including a release issued at
//! or after the deadline), `disarmed` (nothing was held), `no_resume_report` or
//! `unknown_arm`. `_at_ms` values are
//! wall-clock Unix milliseconds; `_mono_ms` values compare within one
//! incarnation only.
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
    global, ArmedWarmPool, WarmPoolArrival, WarmPoolRegistry, WarmPoolResume, WarmPoolResumeCause,
    MAX_ARMS, MAX_HOLD, MAX_REACH_WINDOW,
};
use layer2_core::warm_pool::{WarmPoolHolder, WarmPoolPoint};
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
/// A released holder that is re-driving finishes that replay before it resumes.
const RESUME_BUDGET: Duration = REPLAY_BUDGET;
/// A relayed `wait` may block for the whole reach window.
const RELAY_READ_TIMEOUT: Duration = Duration::from_secs(1_000);
const MAX_REPLAYS: u32 = 64;
const LOCK: &str = "warm pool qualification arms lock";

/// FP2 lives in Layer 3; this observer forwards it to the arm registry.
struct ClaimCreatedFailpoint;

#[async_trait::async_trait]
impl layer3_adapter::warm_pool_qualification::ClaimCreatedHook for ClaimCreatedFailpoint {
    async fn claim_created(
        &self,
        claim: layer3_adapter::warm_pool_qualification::CreatedClaim<'_>,
    ) {
        global()
            .reach(
                WarmPoolPoint::ClaimAfterClaimCreate,
                &[claim.claim_key, claim.sandbox_id],
                WarmPoolHolder {
                    op_id: Some(claim.op_id),
                    op_fence: Some(claim.op_fence),
                    claim_name: Some(claim.claim_name),
                    claim_uid: Some(claim.claim_uid),
                    sandbox_id: Some(claim.sandbox_id),
                    pool_id: Some(claim.pool_id),
                },
            )
            .await;
    }
}

/// Serve the control socket and install the FP2 observer when
/// `CHRONO_WPV2_QUAL_SOCKET` is set; otherwise do nothing.
pub(crate) fn spawn_from_env(
    stop: watch::Receiver<bool>,
    store: stale::StaleRecordStore,
) -> Option<JoinHandle<()>> {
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
    let identity = crate::telemetry::evidence::process();
    tracing::warn!(path = %path.display(), "warm pool qualification failpoints are live");
    Some(tokio::spawn(serve(
        listener,
        Arc::new(
            Control::new(
                global(),
                identity.pod.clone(),
                identity.pod_uid.clone(),
                identity.incarnation.clone(),
            )
            .with_stale_store(store),
        ),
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
    pod_uid: Option<String>,
    /// Distinguishes this process from an earlier one in the same Pod.
    incarnation: String,
    arms: Mutex<HashMap<String, Arc<ArmedWarmPool>>>,
    /// Released FP5 arms, each awaiting one `record-reconcile-stale`.
    released: Mutex<Vec<stale::Released>>,
    stale: Option<stale::StaleRecordStore>,
    next: AtomicU64,
}

impl Control {
    pub(crate) fn new(
        registry: &'static WarmPoolRegistry,
        pod: String,
        pod_uid: Option<String>,
        incarnation: String,
    ) -> Self {
        Self {
            registry,
            pod,
            pod_uid,
            incarnation,
            arms: Mutex::new(HashMap::new()),
            released: Mutex::new(Vec::new()),
            stale: None,
            next: AtomicU64::new(0),
        }
    }

    /// Serve `record-reconcile-stale` through `store`.
    pub(crate) fn with_stale_store(mut self, store: stale::StaleRecordStore) -> Self {
        self.stale = Some(store);
        self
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
            ["release", arm_id] => self.release(arm_id).await,
            ["record-reconcile-stale", arm_id] => self.record_reconcile_stale(arm_id).await,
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
        let view = json!({
            "reached": arrival.is_some(),
            "arm_id": arm_id,
            "member": self.member(),
        });
        match arrival {
            Some(arrival) => merged(view, self.holder(arm.selector(), &arrival)),
            None => merged(view, json!({ "pod": Value::Null, "op_fence": Value::Null })),
        }
    }

    /// The answering Agent Manager process.
    fn member(&self) -> Value {
        json!({
            "pod": self.pod,
            "pod_uid": self.pod_uid,
            "incarnation": self.incarnation,
        })
    }

    /// The held operation's identity and its measured arrival.
    fn holder(&self, selector: &str, arrival: &WarmPoolArrival) -> Value {
        json!({
            "pod": self.pod,
            "pod_uid": self.pod_uid,
            "incarnation": self.incarnation,
            "point": arrival.point.as_str(),
            "hold_id": arrival.hold_id,
            "selector": selector,
            "selectors": arrival.selectors,
            "op_id": arrival.op_id,
            "op_fence": arrival.op_fence,
            "claim_name": arrival.claim_name,
            "claim_uid": arrival.claim_uid,
            "sandbox_id": arrival.sandbox_id,
            "pool_id": arrival.pool_id,
            "hold_ms": arrival.hold_ms,
            "reached_at_ms": arrival.reached_at_ms,
            "reached_mono_ms": arrival.reached_mono_ms,
            "release_at_ms": arrival.release_at_ms,
        })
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

    /// Release the arm, then report what its holder measured when it resumed.
    async fn release(&self, arm_id: &str) -> Value {
        let arm = self.arms.lock().expect(LOCK).remove(arm_id);
        let Some(arm) = arm else {
            let view = json!({
                "released": false,
                "release_cause": "unknown_arm",
                "reached": false,
                "arm_id": arm_id,
                "member": self.member(),
            });
            return merged(view, self.member());
        };
        arm.release();
        // A holder sends its arrival before it can resume, so both are known
        // once it reports. An unreached arm has no holder and answers at once.
        let resume = arm.resumed(Instant::now() + RESUME_BUDGET).await;
        let arrival = arm.reached(Instant::now()).await;
        let cause = match (&arrival, &resume) {
            (_, Some(resume)) => resume.cause.as_str(),
            (Some(_), None) => "no_resume_report",
            (None, None) => "disarmed",
        };
        let view = json!({
            "released": resume
                .as_ref()
                .is_some_and(|resume| resume.cause == WarmPoolResumeCause::Released),
            "release_cause": cause,
            "reached": arrival.is_some(),
            "arm_id": arm_id,
            "member": self.member(),
        });
        // A release always names the answering member; it is the holder when
        // anything was held, since arms are per process.
        let view = match &arrival {
            Some(arrival) => {
                self.keep_released(arm_id, arm.selector(), arrival);
                merged(view, self.holder(arm.selector(), arrival))
            }
            None => merged(view, self.member()),
        };
        match resume {
            Some(resume) => merged(view, resume_view(&resume)),
            None => view,
        }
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

/// What the holder measured when it resumed; release times only for a release.
fn resume_view(resume: &WarmPoolResume) -> Value {
    let released = resume.cause == WarmPoolResumeCause::Released;
    json!({
        "resumed_at_ms": resume.resumed_at_ms,
        "resumed_mono_ms": resume.resumed_mono_ms,
        "held_ms": resume.held_ms,
        "released_at_ms": released.then_some(resume.resumed_at_ms),
        "released_mono_ms": released.then_some(resume.resumed_mono_ms),
    })
}

/// `view` with every field of the object `extra` added.
fn merged(mut view: Value, extra: Value) -> Value {
    if let (Value::Object(fields), Value::Object(extra)) = (&mut view, extra) {
        fields.extend(extra);
    }
    view
}

fn refusal(reason: &str) -> Value {
    json!({ "error": reason })
}

pub(crate) mod stale;

#[cfg(test)]
#[path = "qual_ctl_tests.rs"]
mod tests;
