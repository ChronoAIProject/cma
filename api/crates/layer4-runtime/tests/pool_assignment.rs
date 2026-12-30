//! Exercise the shipped binary and stdio protocol, including retained-home restart.
use std::{collections::BTreeMap, net::SocketAddr, path::PathBuf, process::Stdio, time::Duration};

use layer3_adapter::{
    runtime_bootstrap::{
        validate_bootstrap_receipt_for_home, RuntimeBootstrapReceipt, RuntimeBootstrapRequest,
        RUNTIME_BOOTSTRAP_VERSION,
    },
    wire::{v4::*, FencedRequest, RequestFrame, ResponseFrame},
    RuntimeStatus, RuntimeStatusRequest,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
};

#[path = "support/http_response.rs"]
mod http_response;

struct Fixture {
    root: PathBuf,
    address: SocketAddr,
}

impl Fixture {
    fn new() -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        Self::with_address(listener.local_addr().unwrap())
    }

    fn with_address(address: SocketAddr) -> Self {
        // Model the real retained home/state/transfer mounts with canonical
        // roots. Indexed startup refuses symlink ancestors and absent mounts.
        let root = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "cmac-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..16]
        ));
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("transfer")).unwrap();
        Self { root, address }
    }

    fn socket(&self) -> PathBuf {
        self.root.join("assign.sock")
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_layer4-runtime"));
        command
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("NO_COLOR", "1")
            .env("CHRONO_RUNTIME_BOOTSTRAP_SOCKET", self.socket())
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    async fn waiting(&self, uid: &str) -> tokio::process::Child {
        let ambient = self.root.join(format!("ambient-{uid}"));
        let directory = ambient.join("cma-checkpoints/runtime-state");
        std::fs::create_dir_all(&directory).unwrap();
        // Assignment must select retained transfer storage before reading the image-local state.
        let operation_id = "image-build-install";
        let request_sha256 = "8cef7316277f829b941ef8554c5f86206e9d7533515d3e7bec6e64e0c8eee9b6";
        std::fs::write(
            directory.join("install-v2.json"),
            serde_json::to_vec(&serde_json::json!({
                "state": "completed", "version": 2, "sandbox_id": "native-tools-fixture",
                "request": {
                    "operation_id": operation_id, "request_sha256": request_sha256,
                    "commands": [], "timeout_s": 600, "total_timeout_s": 1800, "output_limit": 32768,
                },
                "receipt": {
                    "operation_id": operation_id, "request_sha256": request_sha256, "commands": [],
                },
            }))
            .unwrap(),
        )
        .unwrap();
        let mut child = self
            .command()
            .arg("--wait-for-assignment")
            .env("CHRONO_RUNTIME_POD_UID", uid)
            .env("CHRONO_RUNTIME_BIND", self.address.to_string())
            .env("TMPDIR", ambient)
            .spawn()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            while tokio::net::UnixStream::connect(self.socket())
                .await
                .is_err()
            {
                assert!(
                    child.try_wait().unwrap().is_none(),
                    "waiting runtime exited"
                );
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        child
    }

    fn request(&self) -> RuntimeBootstrapRequest {
        RuntimeBootstrapRequest {
            version: RUNTIME_BOOTSTRAP_VERSION,
            staging_startup_failure: None,
            staging_startup_confirmed: false,
            pod_uid: "original-pod".into(),
            environment: BTreeMap::from([
                ("CHRONO_SANDBOX_ID".into(), "sbx_cli".into()),
                ("CHRONO_RUNTIME_GENERATION".into(), "1".into()),
                ("CHRONO_RUNTIME_HOME_IDENTITY".into(), "a".repeat(43)),
                ("CHRONO_RUNTIME_CONTROL_TOKEN".into(), "b".repeat(64)),
                ("CHRONO_RUNTIME_BIND".into(), self.address.to_string()),
                (
                    "CHRONO_RUNTIME_HOME".into(),
                    self.root.join("home").to_string_lossy().into_owned(),
                ),
                (
                    "CHRONO_RUNTIME_STATE_ROOT".into(),
                    self.root.join("state").to_string_lossy().into_owned(),
                ),
                (
                    "TMPDIR".into(),
                    self.root.join("transfer").to_string_lossy().into_owned(),
                ),
            ]),
        }
    }

    async fn assign(&self, request: &RuntimeBootstrapRequest, success: bool) {
        let mut child = self
            .command()
            .arg("--assign-runtime")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(request).unwrap())
            .await
            .unwrap();
        let output = tokio::time::timeout(Duration::from_secs(15), child.wait_with_output())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(output.status.success(), success);
        assert_private(&output, request);
        if success {
            serde_json::from_slice::<RuntimeBootstrapReceipt>(&output.stdout)
                .unwrap()
                .validate_for(request)
                .unwrap();
        } else {
            assert!(output.stdout.is_empty());
        }
    }

    async fn network_closed(&self) -> bool {
        tokio::net::TcpStream::connect(self.address).await.is_err()
    }

    async fn status(&self, request: &RuntimeBootstrapRequest) -> RuntimeStatus {
        let client = client(2);
        let liveness = format!("http://{}/livez", self.address);
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if client.get(&liveness).send().await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        Self::status_at(&client, self.address, request).await
    }

    async fn status_at(
        client: &reqwest::Client,
        address: SocketAddr,
        request: &RuntimeBootstrapRequest,
    ) -> RuntimeStatus {
        let control = format!("http://{address}/runtime/control");
        let frame = RequestFrame::RuntimeStatus(assigned_runtime(request));
        for token in [None, Some("wrong")] {
            let mut call = client.post(&control).json(&frame);
            if let Some(token) = token {
                call = call.header("x-cma-runtime-token", token);
            }
            http_response::assert_status(
                call.send().await.unwrap(),
                reqwest::StatusCode::UNAUTHORIZED,
            )
            .await;
        }
        let response = client
            .post(&control)
            .header(
                "x-cma-runtime-token",
                &request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"],
            )
            .json(&frame)
            .send()
            .await
            .expect("authenticated runtime control request failed");
        let ResponseFrame::RuntimeStatus(status) =
            http_response::checked_json(response, |status| status.is_success()).await
        else {
            panic!("expected authenticated runtime status");
        };
        status
    }

    async fn bootstrap(
        &self,
        assignment: &RuntimeBootstrapRequest,
        status: &RuntimeStatus,
        payload: &BootstrapRuntimePayload,
        fence: u64,
    ) -> BootstrapRuntimeResponse {
        let client = client(10);
        let identity = assigned_runtime(assignment);
        let request = FencedRequest::new_v4(
            fence,
            payload.clone(),
            MutationProvenance {
                originating_fence: 1,
                runtime: RuntimeIdentity {
                    sandbox_id: identity.sandbox_id,
                    generation: identity.generation,
                    home_identity: identity.home_identity,
                    boot_id: status.boot_id.clone(),
                },
                workspace_id: None,
            },
        );
        let env = &assignment.environment;
        let response = client
            .post(format!("http://{}{BOOTSTRAP_RUNTIME_PATH}", self.address))
            .header("x-cma-runtime-token", &env["CHRONO_RUNTIME_CONTROL_TOKEN"])
            .json(&request)
            .send()
            .await
            .unwrap();
        let receipt = http_response::checked_json(response, |status| status.is_success()).await;
        let runtime_home = env["CHRONO_RUNTIME_HOME"].as_ref();
        validate_bootstrap_receipt_for_home(&request, &receipt, runtime_home).unwrap();
        receipt
    }
}

/// Read the bound port from this child, preserving all stderr for the caller.
async fn wait_for_listener(runtime: &mut Child, deadline: Duration) -> (SocketAddr, Vec<u8>) {
    let mut stderr = BufReader::new(runtime.stderr.take().unwrap());
    let mut startup = Vec::new();
    let bound = tokio::time::timeout(deadline, async {
        loop {
            let start = startup.len();
            let bytes = stderr.read_until(b'\n', &mut startup).await.unwrap();
            assert!(
                bytes != 0,
                "runtime exited before binding: {}",
                String::from_utf8_lossy(&startup)
            );
            let line = String::from_utf8_lossy(&startup[start..]);
            if let Some((_, fields)) = line.split_once("runtime supervisor listening ") {
                let address: SocketAddr = fields
                    .split_whitespace()
                    .find_map(|field| field.strip_prefix("bind="))
                    .expect("listener event has no bind address")
                    .parse()
                    .unwrap();
                assert!(address.ip().is_loopback() && address.port() != 0);
                break address;
            }
        }
    })
    .await
    .expect("runtime did not report its bound listener");
    startup.extend_from_slice(stderr.buffer());
    runtime.stderr = Some(stderr.into_inner());
    (bound, startup)
}

fn assigned_runtime(assignment: &RuntimeBootstrapRequest) -> RuntimeStatusRequest {
    let values = &assignment.environment;
    RuntimeStatusRequest {
        sandbox_id: values["CHRONO_SANDBOX_ID"].clone(),
        generation: values["CHRONO_RUNTIME_GENERATION"].parse().unwrap(),
        home_identity: values["CHRONO_RUNTIME_HOME_IDENTITY"].clone(),
    }
}

fn client(timeout_seconds: u64) -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(timeout_seconds))
        .build()
        .unwrap()
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn assert_private(output: &std::process::Output, request: &RuntimeBootstrapRequest) {
    let token = &request.environment["CHRONO_RUNTIME_CONTROL_TOKEN"];
    for bytes in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains(token));
        assert!(!String::from_utf8_lossy(bytes).contains("CHRONO_RUNTIME_CONTROL_TOKEN"));
    }
}

#[tokio::test]
async fn assignment_cli_gates_network_authenticates_and_rebinds_retained_home_after_restart() {
    let fixture = Fixture::new();
    let mut runtime = fixture.waiting("original-pod").await;
    assert!(fixture.network_closed().await);
    assert!(!fixture.root.join("state").exists());
    let mut request = fixture.request();
    let mut wrong = request.clone();
    wrong.pod_uid = "replacement-pod".into();
    fixture.assign(&wrong, false).await;
    assert!(fixture.network_closed().await);
    fixture.assign(&request, true).await;
    let original = fixture.status(&request).await;
    assert!(!original.installation_ready);
    let installation = BootstrapRuntimePayload {
        rt_op_id: "a".repeat(64),
        credential: CredentialPlan {
            value: layer3_adapter::RuntimeCredential::new("fixture-only"),
            custody_generation: Some(1),
            github_route: None,
        },
        install: CommandPlan {
            commands: vec!["printf 'installed\\n' >> installation-count".into()],
            timeout_seconds: 5,
            total_timeout_seconds: 10,
            output_limit_bytes: 1024,
        },
        default_workspace: WorkspacePlan {
            workspace_id: "workspace-original".into(),
            name: "project".into(),
            source: layer3_adapter::WorkspaceSource::Init,
            clone_depth: 1,
            repository_connection_id: None,
        },
    };
    let installed = fixture
        .bootstrap(&request, &original, &installation, 1)
        .await;
    assert!(fixture.status(&request).await.installation_ready);
    let runtime_state = fixture.root.join("transfer/cma-checkpoints/runtime-state");
    let persistent_journal = runtime_state.join("install-v2.json");
    let journal_before = std::fs::read(&persistent_journal).unwrap();
    let authority: serde_json::Value = serde_json::from_slice(&journal_before).unwrap();
    assert_eq!(authority["sandbox_id"], "sbx_cli");
    assert_eq!(authority["state"], "completed");
    fixture.assign(&request, true).await;
    assert_eq!(fixture.status(&request).await.boot_id, original.boot_id);
    wrong = request.clone();
    wrong
        .environment
        .insert("CHRONO_SANDBOX_ID".into(), "other".into());
    fixture.assign(&wrong, false).await;
    std::fs::write(fixture.root.join("home/retained.txt"), "retained").unwrap();
    runtime.kill().await.unwrap();
    assert_private(&runtime.wait_with_output().await.unwrap(), &request);
    // A killed Pod leaves a stale socket. A new Pod must receive a fresh UID
    // and generation while keeping the existing home and process boot fence.
    let mut resumed = fixture.waiting("replacement-pod").await;
    fixture.assign(&request, false).await;
    request.pod_uid = "replacement-pod".into();
    request
        .environment
        .insert("CHRONO_RUNTIME_GENERATION".into(), "2".into());
    fixture.assign(&request, true).await;
    let restored = fixture.status(&request).await;
    assert_ne!(restored.boot_id, original.boot_id);
    assert!(restored.installation_ready);
    let replay = fixture
        .bootstrap(&request, &restored, &installation, 2)
        .await;
    assert_eq!(replay.receipt, installed.receipt);
    assert_eq!(replay.authority_fence, 2);
    assert_eq!(std::fs::read(persistent_journal).unwrap(), journal_before);
    assert_eq!(
        std::fs::read(fixture.root.join("home/installation-count")).unwrap(),
        b"installed\n"
    );
    for uid in ["original-pod", "replacement-pod"] {
        let ambient: serde_json::Value = serde_json::from_slice(
            &std::fs::read(fixture.root.join(format!(
                "ambient-{uid}/cma-checkpoints/runtime-state/install-v2.json"
            )))
            .unwrap(),
        )
        .unwrap();
        assert_eq!(ambient["sandbox_id"], "native-tools-fixture");
        assert_eq!(ambient["state"], "completed");
    }
    assert_eq!(
        std::fs::read(fixture.root.join("home/retained.txt")).unwrap(),
        b"retained"
    );
    resumed.kill().await.unwrap();
    assert_private(&resumed.wait_with_output().await.unwrap(), &request);
}

fn faulty_request(fixture: &Fixture, incarnation: &str) -> RuntimeBootstrapRequest {
    use layer3_adapter::runtime_bootstrap::StagingStartupFailure;
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut request = fixture.request();
    let sandbox_id = "sbx_00000000000000000000000000000001";
    request
        .environment
        .insert("CHRONO_SANDBOX_ID".into(), sandbox_id.into());
    let now = SystemTime::now();
    let expiry = now.duration_since(UNIX_EPOCH).unwrap().as_secs() + 300;
    request.staging_startup_failure = Some(
        StagingStartupFailure::from_setting(
            Some("staging"),
            &format!("{sandbox_id}:{expiry}"),
            now,
        )
        .unwrap()
        .bind_incarnation(incarnation)
        .unwrap(),
    );
    request
}

#[tokio::test]
async fn staging_startup_failure_requires_exact_confirmation_and_clears_on_the_same_home() {
    let fixture = Fixture::new();
    let mut request = faulty_request(&fixture, "original-incarnation");
    let runtime = fixture.waiting("original-pod").await;
    let mut confirm = request.clone();
    confirm.staging_startup_confirmed = true;
    fixture.assign(&confirm, false).await;

    let mut wrong = request.clone();
    wrong
        .environment
        .insert("CHRONO_SANDBOX_ID".into(), "sbx_untargeted".into());
    fixture.assign(&wrong, false).await;
    fixture.assign(&request, true).await;
    assert!(fixture.network_closed().await);

    let mut obsolete = faulty_request(&fixture, "obsolete-incarnation");
    obsolete.staging_startup_confirmed = true;
    fixture.assign(&obsolete, false).await;
    fixture.assign(&confirm, true).await;
    let mut ordinary = request.clone();
    ordinary.staging_startup_failure = None;
    fixture.assign(&ordinary, false).await;
    let output = tokio::time::timeout(Duration::from_secs(10), runtime.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_private(&output, &request);
    let logs = [output.stdout, output.stderr].concat();
    assert!(String::from_utf8_lossy(&logs).contains("runtime startup interrupted after assignment"));
    assert!(!fixture.root.join("state").exists());
    request.staging_startup_failure = None;
    let mut recovered = fixture.waiting("original-pod").await;
    fixture.assign(&request, true).await;
    assert!(!fixture.status(&request).await.installation_ready);
    recovered.kill().await.unwrap();
}

#[tokio::test]
async fn ordinary_reassignment_before_confirmation_disarms_the_running_process() {
    let fixture = Fixture::new();
    let request = faulty_request(&fixture, "disarmed-incarnation");
    let mut runtime = fixture.waiting("original-pod").await;
    fixture.assign(&request, true).await;

    let mut ordinary = request.clone();
    ordinary.staging_startup_failure = None;
    fixture.assign(&ordinary, true).await;
    let mut stale_confirmation = request;
    stale_confirmation.staging_startup_confirmed = true;
    fixture.assign(&stale_confirmation, false).await;
    fixture.assign(&ordinary, true).await;
    assert!(!fixture.status(&ordinary).await.installation_ready);
    assert!(runtime.try_wait().unwrap().is_none());
    runtime.kill().await.unwrap();
}

#[tokio::test]
async fn staging_startup_failure_without_confirmation_permits_disarmed_reassignment() {
    use layer3_adapter::runtime_bootstrap::NATIVE_ASSIGNMENT_DEADLINE;

    // Let the runtime reserve its own port. The listener event identifies
    // this child even if another fixture is starting at the same time.
    let fixture = Fixture::with_address("127.0.0.1:0".parse().unwrap());
    let request = faulty_request(&fixture, "unconfirmed-incarnation");
    let mut runtime = fixture.waiting("original-pod").await;
    fixture.assign(&request, true).await;
    // Simulate an accepted request whose receipt or post-delivery proof the
    // manager could not use. There is no confirmation for this incarnation.
    let deadline = NATIVE_ASSIGNMENT_DEADLINE + Duration::from_secs(20);
    let (address, startup) = wait_for_listener(&mut runtime, deadline).await;
    let control_client = client(2);
    let mut ordinary = request.clone();
    ordinary.staging_startup_failure = None;
    let mut changed = ordinary.clone();
    changed
        .environment
        .insert("CHRONO_RUNTIME_GENERATION".into(), "2".into());
    fixture.assign(&changed, false).await;
    fixture.assign(&ordinary, true).await;
    fixture.assign(&ordinary, true).await;
    let status = Fixture::status_at(&control_client, address, &ordinary).await;
    status.validate_for(&assigned_runtime(&ordinary)).unwrap();
    assert!(!status.installation_ready);

    let mut stale_confirmation = request.clone();
    stale_confirmation.staging_startup_confirmed = true;
    fixture.assign(&stale_confirmation, false).await;
    fixture.assign(&request, false).await;
    assert_eq!(
        Fixture::status_at(&control_client, address, &ordinary)
            .await
            .installation_ready,
        status.installation_ready
    );
    runtime.kill().await.unwrap();
    let output = runtime.wait_with_output().await.unwrap();
    let logs = [startup, output.stdout, output.stderr].concat();
    assert!(
        !String::from_utf8_lossy(&logs).contains("runtime startup interrupted after assignment")
    );
}
