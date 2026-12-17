use std::env;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::jsonrpc::{parse_line, RpcError, RpcId, RpcMessage, RpcPeer};

const MAX_STDERR_BYTES: usize = 8192;
const MANAGED_PACKAGE_ROOT: &str = "/usr/local/lib/node_modules/@openai/codex";
const SYSTEM_CA_BUNDLE: &str = "/etc/ssl/certs/ca-certificates.crt";

// The packaged client negotiates HTTP/2 when given an explicit CA bundle.
fn default_ca_bundle(
    codex: Option<&OsStr>,
    ssl: Option<&OsStr>,
    bundle: &str,
) -> Option<(String, String)> {
    (codex.is_none_or(OsStr::is_empty)
        && ssl.is_none_or(OsStr::is_empty)
        && Path::new(bundle).is_file())
    .then(|| ("CODEX_CA_CERTIFICATE".into(), bundle.into()))
}

#[derive(Debug, Clone)]
pub struct CodexNotification {
    pub method: String,
    pub params: Value,
}

#[derive(Debug, Clone)]
pub struct CodexServerRequest {
    pub id: RpcId,
    pub method: String,
    pub params: Value,
}

#[derive(Debug, Clone)]
pub struct StopCapability {
    pub seal_version: Option<u64>,
    pub listener_incarnation: String,
}

pub type NotificationHandler = Arc<dyn Fn(CodexNotification) + Send + Sync>;
pub type ServerRequestHandler = Arc<dyn Fn(CodexServerRequest) + Send + Sync>;
pub type ExitHandler = Arc<dyn Fn() + Send + Sync>;

pub struct CodexProc {
    peer: RpcPeer,
    alive: Arc<AtomicBool>,
    exit_code: Arc<Mutex<Option<i32>>>,
    stderr_tail: Arc<Mutex<Vec<u8>>>,
}

pub fn resolve_codex_binary() -> (PathBuf, Vec<(String, String)>) {
    let candidate = env::var_os("CODEX_NATIVE_PATH")
        .filter(|v| !v.is_empty())
        .or_else(|| env::var_os("CODEX_PATH").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let native = PathBuf::from("/usr/local/bin/codex-native");
            if native.exists() {
                native
            } else {
                PathBuf::from("/usr/local/bin/codex")
            }
        });

    let mut extra_env = Vec::new();
    let mut codex_path_dir = candidate
        .canonicalize()
        .ok()
        .and_then(|p| {
            p.parent()
                .and_then(Path::parent)
                .map(|v| v.join("codex-path"))
        })
        .filter(|dir| dir.is_dir());

    if codex_path_dir.is_none() {
        for (platform, target) in [
            ("x64", "x86_64-unknown-linux-musl"),
            ("arm64", "aarch64-unknown-linux-musl"),
        ] {
            let fallback = PathBuf::from(MANAGED_PACKAGE_ROOT).join(format!(
                "node_modules/@openai/codex-linux-{platform}/vendor/{target}/codex-path"
            ));
            if fallback.is_dir() {
                codex_path_dir = Some(fallback);
                break;
            }
        }
    }

    if let Some(dir) = codex_path_dir {
        let dir_str = dir.to_string_lossy().into_owned();
        let current = env::var("PATH").unwrap_or_default();
        if !current.split(':').any(|part| part == dir_str) {
            let updated = if current.is_empty() {
                dir_str
            } else {
                format!("{dir_str}:{current}")
            };
            extra_env.push(("PATH".into(), updated));
        }
    }

    if env::var_os("CODEX_MANAGED_BY_NPM").is_none() {
        extra_env.push(("CODEX_MANAGED_BY_NPM".into(), "1".into()));
    }
    if env::var_os("CODEX_MANAGED_PACKAGE_ROOT").is_none()
        && Path::new(MANAGED_PACKAGE_ROOT).is_dir()
    {
        extra_env.push((
            "CODEX_MANAGED_PACKAGE_ROOT".into(),
            MANAGED_PACKAGE_ROOT.into(),
        ));
    }

    extra_env.extend(default_ca_bundle(
        env::var_os("CODEX_CA_CERTIFICATE").as_deref(),
        env::var_os("SSL_CERT_FILE").as_deref(),
        SYSTEM_CA_BUNDLE,
    ));
    (candidate, extra_env)
}

impl CodexProc {
    pub fn spawn(
        on_notification: NotificationHandler,
        on_request: ServerRequestHandler,
        on_exit: ExitHandler,
    ) -> Result<Arc<Self>, RpcError> {
        let (binary, extra_env) = resolve_codex_binary();
        let mut cmd = Command::new(&binary);
        cmd.arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            // Keep kill_on_drop(false): recovery.py relies on bridge SIGTERM
            // closing native stdin cleanly without signaling native.
            .kill_on_drop(false);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().map_err(|e| {
            RpcError::internal_error(format!("Failed to launch codex app-server: {e}"))
        })?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| RpcError::internal_error("codex app-server stdin unavailable"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| RpcError::internal_error("codex app-server stdout unavailable"))?;
        let stderr = child.stderr.take();

        let proc = Self::from_streams(stdin, stdout, on_notification, on_request, on_exit.clone());

        if let Some(stderr) = stderr {
            let tail = Arc::clone(&proc.stderr_tail);
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut reader = stderr;
                let mut buf = [0u8; 2048];
                while let Ok(n) = reader.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let mut guard = tail.lock().await;
                    guard.extend_from_slice(&buf[..n]);
                    if guard.len() > MAX_STDERR_BYTES {
                        let excess = guard.len() - MAX_STDERR_BYTES;
                        guard.drain(..excess);
                    }
                }
            });
        }

        let alive = Arc::clone(&proc.alive);
        let exit_code = Arc::clone(&proc.exit_code);
        let peer = proc.peer.clone();
        tokio::spawn(async move {
            let code = child.wait().await.ok().and_then(|s| s.code());
            *exit_code.lock().await = code;
            alive.store(false, Ordering::SeqCst);
            peer.fail_all_pending("codex app-server exited").await;
            on_exit();
        });

        Ok(proc)
    }

    pub fn from_streams<W, R>(
        writer: W,
        reader: R,
        on_notification: NotificationHandler,
        on_request: ServerRequestHandler,
        on_exit: ExitHandler,
    ) -> Arc<Self>
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncRead + Unpin + Send + 'static,
    {
        let tx = RpcPeer::spawn_line_writer(writer);
        let peer = RpcPeer::new(tx);
        let alive = Arc::new(AtomicBool::new(true));
        let exit_code = Arc::new(Mutex::new(None));
        let stderr_tail = Arc::new(Mutex::new(Vec::new()));

        let proc = Arc::new(Self {
            peer: peer.clone(),
            alive: Arc::clone(&alive),
            exit_code,
            stderr_tail,
        });

        tokio::spawn(async move {
            let mut lines = BufReader::new(reader).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if line.trim().is_empty() {
                    continue;
                }
                match parse_line(&line) {
                    Ok(RpcMessage::Response { id, result, error }) => {
                        peer.resolve_response(id, result, error).await;
                    }
                    Ok(RpcMessage::Notification { method, params }) => {
                        on_notification(CodexNotification { method, params });
                    }
                    Ok(RpcMessage::Request { id, method, params }) => {
                        on_request(CodexServerRequest { id, method, params });
                    }
                    Err(_) => {}
                }
            }
            alive.store(false, Ordering::SeqCst);
            peer.fail_all_pending("codex app-server stream closed")
                .await;
            on_exit();
        });

        proc
    }

    pub async fn initialize(&self) -> Result<Value, RpcError> {
        let result = self
            .send_request(
                "initialize",
                json!({
                    "clientInfo": {
                        "name": "cma-codex-acp",
                        "version": env!("CARGO_PKG_VERSION")
                    },
                    "capabilities": {
                        "experimentalApi": true
                    }
                }),
            )
            .await?;
        self.send_notification("initialized", json!({}))?;
        Ok(result)
    }

    pub async fn send_request(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        if !self.is_alive() {
            return Err(RpcError::internal_error("codex app-server is not running"));
        }
        self.peer.send_request(method, params).await
    }

    pub fn interrupt_turn(&self, thread_id: &str, turn_id: &str) {
        // The prompt resolves on its own terminal or seal, independently of the RPC reply.
        if self.is_alive() {
            let _ = self.peer.send_unobserved_request(
                "turn/interrupt",
                json!({ "threadId": thread_id, "turnId": turn_id }),
            );
        }
    }

    pub fn send_notification(&self, method: &str, params: Value) -> Result<(), RpcError> {
        self.peer.send_notification(method, params)
    }

    pub fn send_response(&self, id: RpcId, result: Value) {
        self.peer.send_response(id, result);
    }

    pub fn send_error(&self, id: RpcId, error: RpcError) {
        self.peer.send_error(id, error);
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(Ordering::SeqCst)
    }

    pub async fn stop_capability(&self, thread_id: &str) -> Option<StopCapability> {
        let value = self
            .send_request("turn/stopCapability", json!({ "threadId": thread_id }))
            .await
            .ok()?;
        let binding_version = value.get("bindingVersion").and_then(Value::as_u64)?;
        let incarnation = value
            .get("listenerIncarnation")
            .and_then(Value::as_str)?
            .to_owned();
        if binding_version != 1 || incarnation.is_empty() || incarnation.len() > 128 {
            return None;
        }
        let seal_version = value.get("sealVersion").and_then(Value::as_u64);
        Some(StopCapability {
            seal_version,
            listener_incarnation: incarnation,
        })
    }
}

#[test]
fn packaged_ca_default_preserves_explicit_trust_and_older_images() {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let empty = Some(OsStr::new(""));
    let custom = Some(OsStr::new("/fixture/custom.pem"));
    for (codex, ssl) in [(None, None), (empty, None), (None, empty), (empty, empty)] {
        assert_eq!(
            default_ca_bundle(codex, ssl, file),
            Some(("CODEX_CA_CERTIFICATE".into(), file.into()))
        );
    }
    for (codex, ssl) in [
        (custom, None),
        (None, custom),
        (empty, custom),
        (custom, custom),
    ] {
        assert_eq!(default_ca_bundle(codex, ssl, file), None);
    }
    assert_eq!(default_ca_bundle(None, None, "/fixture/missing.pem"), None);
    assert_eq!(
        default_ca_bundle(None, None, env!("CARGO_MANIFEST_DIR")),
        None
    );
}
