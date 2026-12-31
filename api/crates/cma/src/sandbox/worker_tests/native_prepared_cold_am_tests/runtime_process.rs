//! Real compiled `layer4-runtime` child process on loopback for cold-AM tests.
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use layer3_adapter::wire::v4::{
    OpenAgentCompleteRequest, OpenAgentCompleteResponse, OPEN_AGENT_COMPLETE_PATH,
};
use layer3_adapter::wire::{RequestFrame, ResponseFrame};
use tokio::process::{Child, Command};

use crate::dependency_test_support::child_listener::ChildListener;

const FAKE_CODEX_ACP: &str = r#"#!/bin/sh
echo "$$" > "$HOME/codex.pid" || exit 15
slot=$(basename "$(dirname "$HOME")")
conv="conv-prepared-$slot"
while IFS= read -r request; do
    case "$request" in
        *session/new*)
            mkdir -p "$HOME/sessions" || exit 16
            printf '{"payload":{"id":"%s"}}\n' "$conv" > "$HOME/sessions/retained.jsonl" || exit 17
            result="{\"sessionId\":\"$conv\"}" ;;
        *session/load*) result='{}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;

pub(super) struct RealRuntimeProcess {
    pub address: SocketAddr,
    pub token: String,
    pub home_path: String,
    pub home_dir: PathBuf,
    pub state_root: PathBuf,
    root: PathBuf,
    child: Child,
}

impl RealRuntimeProcess {
    pub(super) async fn start(assigned_env: &BTreeMap<String, String>) -> Self {
        let binary = runtime_binary_path();
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("cma-p03-l4-{}", uuid::Uuid::new_v4()));
        let home = root.join("home");
        let state = root.join("state");
        let transfer = root.join("transfer");
        let bin = root.join("bin");
        for path in [&home, &state, &transfer, &bin] {
            std::fs::create_dir_all(path).unwrap();
        }
        let codex = bin.join("codex-acp");
        std::fs::write(&codex, FAKE_CODEX_ACP).unwrap();
        std::fs::set_permissions(&codex, std::fs::Permissions::from_mode(0o755)).unwrap();

        let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
        let address = reservation.address;

        let token = assigned_env
            .get("CHRONO_RUNTIME_CONTROL_TOKEN")
            .cloned()
            .expect("native assignment must carry CHRONO_RUNTIME_CONTROL_TOKEN");
        let home_path = home.to_string_lossy().into_owned();
        let path_env = format!("{}:/usr/local/bin:/usr/bin:/bin", bin.display());

        let mut command = Command::new(&binary);
        command.env_clear();
        for (key, value) in assigned_env {
            if matches!(
                key.as_str(),
                "CHRONO_RUNTIME_BIND"
                    | "CHRONO_RUNTIME_HOME"
                    | "CHRONO_RUNTIME_STATE_ROOT"
                    | "CHRONO_UPSTREAM_BASE_URL"
                    | "CHRONO_UPSTREAM_BIND"
                    | "CHRONO_PLATFORM_BASE_URL"
                    | "CHRONO_PLATFORM_PROXY_BIND"
                    | "HOME"
                    | "PATH"
                    | "TMPDIR"
            ) {
                continue;
            }
            command.env(key, value);
        }
        command
            .env("CHRONO_RUNTIME_BIND", address.to_string())
            .env("CHRONO_RUNTIME_HOME", &home_path)
            .env("CHRONO_RUNTIME_STATE_ROOT", state.to_str().unwrap())
            .env("HOME", &home_path)
            .env("TMPDIR", transfer.to_str().unwrap())
            .env("PATH", path_env)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command
            .spawn()
            .unwrap_or_else(|err| panic!("spawn layer4-runtime ({}): {err}", binary.display()));

        let http = reqwest::Client::new();
        let livez = format!("http://{address}/livez");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                let mut err = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    use tokio::io::AsyncReadExt as _;
                    let _ = stderr.read_to_string(&mut err).await;
                }
                panic!("layer4-runtime exited prematurely with {status}: {err}");
            }
            if let Ok(reply) = http.get(&livez).send().await {
                if reply.status().is_success() {
                    break;
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for layer4-runtime /livez on {address}"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        Self {
            address,
            token,
            home_path,
            home_dir: home,
            state_root: state,
            root,
            child,
        }
    }

    pub(super) fn base_url(&self) -> String {
        format!("http://{}", self.address)
    }

    pub(super) fn ledger_db_path(&self) -> PathBuf {
        self.state_root.join("mutation-ledger-v2/ledger.sqlite3")
    }

    pub(super) fn slot_codex_pid(&self, slot: &str) -> i32 {
        let path = self
            .home_dir
            .join(".cma/agents")
            .join(slot)
            .join("home/codex.pid");
        std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("read codex pid at {}: {err}", path.display()))
            .trim()
            .parse::<i32>()
            .unwrap()
    }

    pub(super) async fn raw_control(&self, request: &RequestFrame) -> ResponseFrame {
        let reply = reqwest::Client::new()
            .post(format!("{}/runtime/control", self.base_url()))
            .header("x-cma-runtime-token", &self.token)
            .json(request)
            .send()
            .await
            .unwrap();
        assert!(
            reply.status().is_success(),
            "raw /runtime/control HTTP {}",
            reply.status()
        );
        reply.json().await.unwrap()
    }

    pub(super) async fn raw_open_agent_complete(
        &self,
        request: &OpenAgentCompleteRequest,
    ) -> OpenAgentCompleteResponse {
        let reply = reqwest::Client::new()
            .post(format!("{}{OPEN_AGENT_COMPLETE_PATH}", self.base_url()))
            .header("x-cma-runtime-token", &self.token)
            .json(request)
            .send()
            .await
            .unwrap();
        let status = reply.status();
        let body = reply.text().await.unwrap();
        assert!(
            status.is_success(),
            "raw open_agent_complete failed ({status}): {body}"
        );
        serde_json::from_str(&body).unwrap()
    }
}

impl Drop for RealRuntimeProcess {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn runtime_binary_path() -> PathBuf {
    if let Some(path) = std::env::var_os("CMA_RUNTIME_TEST_BINARY") {
        return PathBuf::from(path);
    }
    let exe = std::env::current_exe().unwrap();
    let candidate = exe
        .parent()
        .and_then(Path::parent)
        .map(|dir| dir.join("layer4-runtime"))
        .unwrap();
    assert!(
        candidate.is_file(),
        "layer4-runtime binary not found at {}; build with `cargo build --locked -p cma-runtime --bin layer4-runtime` or set CMA_RUNTIME_TEST_BINARY",
        candidate.display()
    );
    candidate
}
