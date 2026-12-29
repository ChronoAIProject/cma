use super::{fixture, git, stage_request, RecoveryFixture};
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner, OWNER_PROTOCOL_VERSION, SANDBOX_OWNER_CHALLENGE_PATH,
    SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER, SANDBOX_RECEIVER_LEASE_MS,
};
use layer3_adapter::wire::v4::{
    InitializeWorkspacePayload, InitializeWorkspaceResponse, INITIALIZE_WORKSPACE_PATH,
};
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokio::time::{advance, sleep, Duration, Instant};

static HOLD: Mutex<Option<PathBuf>> = Mutex::new(None);

// A smudge filter runs inside Git's locked checkout, before it publishes the
// index. Limit its config to this one clone, including in parallel test runs.
pub(in crate::workspace_source) fn configure_first_clone(path: &Path, args: &mut Vec<OsString>) {
    let mut hold = HOLD.lock().unwrap();
    if hold.as_deref() == Some(path) {
        hold.take();
        args.splice(
            0..0,
            [
                "-c".into(),
                "filter.takeover.smudge=mkfifo .git/filter-held && exec sleep 20 > .git/filter-held".into(),
            ],
        );
    }
}

fn owner(fixture: &RecoveryFixture, epoch: u64) -> SandboxTransportOwner {
    SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: serde_json::from_value(
            fixture.envelope(2, 2, ())["provenance"]["runtime"].clone(),
        )
        .unwrap(),
        instance_id: format!("member-{epoch}"),
        epoch,
    }
}

fn authenticated_post(
    fixture: &RecoveryFixture,
    client: &reqwest::Client,
    path: &str,
) -> reqwest::RequestBuilder {
    client
        .post(format!("http://{}{path}", fixture.address))
        .header("x-cma-runtime-token", "1".repeat(64))
}

async fn confirm(
    fixture: &RecoveryFixture,
    client: &reqwest::Client,
    owner: &SandboxTransportOwner,
) {
    let request = authenticated_post(fixture, client, SANDBOX_OWNER_CHALLENGE_PATH).json(owner);
    let challenge: SandboxOwnerChallenge = send(request, "ownership challenge")
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(&challenge.owner, owner);
    assert_eq!(challenge.valid_for_ms, SANDBOX_RECEIVER_LEASE_MS);
    let confirmation = authenticated_post(fixture, client, SANDBOX_OWNER_CONFIRM_PATH).json(
        &SandboxOwnerConfirmation {
            owner: owner.clone(),
            nonce: challenge.nonce,
        },
    );
    let acknowledgement: SandboxOwnerAcknowledgement = send(confirmation, "ownership confirmation")
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(&acknowledgement.owner, owner);
}

// Git and HTTP still have real-time bounds when the receiver clock is paused.
async fn wall_timeout<T>(limit: Duration, work: impl Future<Output = T>) -> Option<T> {
    let (_cancel, cancelled) = std::sync::mpsc::channel::<()>();
    let alarm = tokio::task::spawn_blocking(move || cancelled.recv_timeout(limit));
    tokio::select! {
        result = work => Some(result),
        alarm = alarm => {
            assert_eq!(alarm.unwrap(), Err(std::sync::mpsc::RecvTimeoutError::Timeout));
            None
        }
    }
}

async fn wall_sleep(duration: Duration) {
    tokio::task::spawn_blocking(move || std::thread::sleep(duration))
        .await
        .unwrap();
}

async fn send(request: reqwest::RequestBuilder, operation: &str) -> reqwest::Response {
    wall_timeout(Duration::from_secs(10), request.send())
        .await
        .unwrap_or_else(|| panic!("the runtime did not answer {operation}"))
        .unwrap()
}

async fn with_owner_renewals<T>(
    fixture: &RecoveryFixture,
    client: &reqwest::Client,
    owner: &SandboxTransportOwner,
    challenge_started: Instant,
    work: impl Future<Output = T>,
) -> T {
    let renewal_interval = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS / 3);
    let mut renewal_at = challenge_started + renewal_interval;
    tokio::pin!(work);
    loop {
        // Let receiver timers progress during I/O without importing a
        // runner scheduling gap into the fixture's lease clock.
        let step = (renewal_at - Instant::now()).min(Duration::from_millis(10));
        if !step.is_zero() {
            tokio::select! {
                result = &mut work => return result,
                () = wall_sleep(step) => advance(step).await,
            }
            continue;
        }
        let renewal = confirm(fixture, client, owner);
        tokio::pin!(renewal);
        tokio::select! {
            () = &mut renewal => renewal_at = Instant::now() + renewal_interval,
            result = &mut work => {
                renewal.await;
                return result;
            }
        }
    }
}

fn initialize_request(
    fixture: &RecoveryFixture,
    client: &reqwest::Client,
    owner: &SandboxTransportOwner,
    fence: u64,
    plan: &InitializeWorkspacePayload,
) -> reqwest::RequestBuilder {
    authenticated_post(fixture, client, INITIALIZE_WORKSPACE_PATH)
        .header(SANDBOX_OWNER_HEADER, owner.header().unwrap())
        .json(&fixture.envelope(fence, 2, plan))
}

#[tokio::test]
async fn takeover_during_locked_git_checkout_retries_and_replays_once() {
    let mut runtime = RecoveryFixture::unstarted();
    // This test drives checkout cleanup itself. Keep the background sweep
    // from writing into the fixture while its directory is being removed.
    #[cfg(target_os = "linux")]
    let _paused_sweep =
        crate::supervisor::Supervisor::pause_workspace_sweep_for_test(&runtime.config.home);
    runtime.restart().await;
    runtime.bootstrap().await;
    let home = &runtime.config.home;
    let source = fixture(home);
    fs::write(source.join(".gitattributes"), "z.txt filter=takeover\n").unwrap();
    fs::write(source.join("z.txt"), "last file\n").unwrap();
    git(&source, &["add", ".gitattributes", "z.txt"]);
    git(
        &source,
        &["commit", "-m", "hold the last file during checkout"],
    );

    let mut plan = stage_request();
    plan.workspace.source = layer3_adapter::WorkspaceSource::Clone {
        url: source.to_string_lossy().into_owned(),
        reference: Some("trunk".into()),
    };
    let stage = home.join(".cma/staging").join(&plan.rt_op_id);
    let checkout = stage.join("checkout").join(&plan.workspace.name);
    let published = home.join(&plan.workspace.name);
    *HOLD.lock().unwrap() = Some(checkout.clone());
    let client = reqwest::Client::new();
    let initial_owner = owner(&runtime, 1);
    let first = initialize_request(&runtime, &client, &initial_owner, 2, &plan);
    // Only the fixture advances receiver time. The blocking task prevents
    // Tokio from auto-advancing it while Git or loopback I/O is pending.
    let (release_clock, hold_clock) = std::sync::mpsc::channel::<()>();
    let clock_guard = tokio::task::spawn_blocking(move || hold_clock.recv());
    tokio::time::pause();
    let initial_challenge = Instant::now();
    confirm(&runtime, &client, &initial_owner).await;
    let mut first = tokio::spawn(send(first, "original checkout"));
    // A nonblocking reader sees WouldBlock while the filter holds the FIFO
    // and EOF when it exits, even if its PID has not yet been reaped.
    let wait_for_filter = async {
        loop {
            match fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(checkout.join(".git/filter-held"))
            {
                Ok(mut pipe) => {
                    loop {
                        match pipe.read(&mut [0]) {
                            Err(error) if error.kind() == ErrorKind::WouldBlock => break,
                            Ok(0) => wall_sleep(Duration::from_millis(5)).await,
                            other => panic!("unexpected checkout filter read: {other:?}"),
                        }
                    }
                    break pipe;
                }
                Err(error) => assert_eq!(error.kind(), ErrorKind::NotFound),
            }
            wall_sleep(Duration::from_millis(5)).await;
        }
    };
    let mut filter = with_owner_renewals(
        &runtime,
        &client,
        &initial_owner,
        initial_challenge,
        async {
            tokio::select! {
                filter = wall_timeout(Duration::from_secs(5), wait_for_filter) => {
                    filter.expect("Git never reached its checkout filter")
                }
                response = &mut first => {
                    let response = response.unwrap();
                    let status = response.status();
                    let body = response.text().await.unwrap();
                    panic!("checkout ended before the filter started: {status}: {body}");
                }
            }
        },
    )
    .await;
    let original = fs::File::open(&checkout).unwrap();
    assert!(checkout.join(".git/index.lock").is_file());
    assert_eq!(fs::read(checkout.join("README.md")).unwrap(), b"fixture\n");
    assert!(!checkout.join(".git/info/cma-workspace-id").exists());
    assert!(!stage.join("stage.json").exists());
    assert!(!published.exists());

    let successor = owner(&runtime, 2);
    let replacement = initialize_request(&runtime, &client, &successor, 3, &plan);
    let successor_challenge = Instant::now();
    confirm(&runtime, &client, &successor).await;
    let stale = first.await.unwrap();
    assert_eq!(
        stale.json::<serde_json::Value>().await.unwrap()["code"],
        "manager_ownership_stale"
    );

    // Renew on the manager's one-third cadence and send the replacement
    // after the original lease would have expired.
    let lease = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS);
    let renewal_interval = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS / 3);
    let mut challenge_started = successor_challenge;
    for _ in 0..3 {
        advance(renewal_interval).await;
        challenge_started = Instant::now();
        confirm(&runtime, &client, &successor).await;
    }
    advance(lease - renewal_interval * 3 + Duration::from_millis(1)).await;
    assert!(Instant::now() > successor_challenge + lease);
    let response = with_owner_renewals(
        &runtime,
        &client,
        &successor,
        challenge_started,
        send(replacement, "replacement checkout"),
    )
    .await;
    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(status.is_success(), "{status}: {body}");
    let result: InitializeWorkspaceResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(
        result.receipt.workspace.workspace_id,
        plan.workspace.workspace_id
    );
    assert_ne!(
        fs::metadata(&published).unwrap().ino(),
        original.metadata().unwrap().ino()
    );
    assert!(!published.join(".git/index.lock").exists());
    assert!(!published.join(".git/filter-held").exists());
    assert_eq!(fs::read(published.join("z.txt")).unwrap(), b"last file\n");
    assert!(!checkout.exists());

    wall_timeout(Duration::from_secs(3), async {
        loop {
            match filter.read(&mut [0]) {
                Ok(0) => break,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    wall_sleep(Duration::from_millis(10)).await;
                }
                other => panic!("unexpected checkout filter read: {other:?}"),
            }
        }
    })
    .await
    .expect("the checkout filter survived takeover");
    fs::rename(source, home.join("source-offline")).unwrap();
    let challenge_started = Instant::now();
    confirm(&runtime, &client, &successor).await;
    let replay = initialize_request(&runtime, &client, &successor, 3, &plan);
    let response = with_owner_renewals(
        &runtime,
        &client,
        &successor,
        challenge_started,
        send(replay, "checkout replay"),
    )
    .await;
    let status = response.status();
    let body = response.text().await.unwrap();
    assert!(status.is_success(), "{status}: {body}");
    let replay: InitializeWorkspaceResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(replay, result);
    assert_eq!(fs::read(published.join("setup.log")).unwrap(), b"setup\n");
    tokio::time::resume();
    drop(release_clock);
    assert_eq!(clock_guard.await.unwrap(), Err(std::sync::mpsc::RecvError));
}

#[tokio::test]
async fn checkout_without_owner_renewal_is_refused_after_lease_expiry() {
    let mut runtime = RecoveryFixture::unstarted();
    #[cfg(target_os = "linux")]
    let _paused_sweep =
        crate::supervisor::Supervisor::pause_workspace_sweep_for_test(&runtime.config.home);
    runtime.restart().await;
    runtime.bootstrap().await;
    let client = reqwest::Client::new();
    let owner = owner(&runtime, 1);
    confirm(&runtime, &client, &owner).await;
    // The lease starts before acknowledgement, so a full lease after it
    // guarantees expiry without assuming a particular handshake duration.
    sleep(Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS)).await;

    let plan = stage_request();
    let response = send(
        initialize_request(&runtime, &client, &owner, 2, &plan),
        "checkout after lease expiry",
    )
    .await;
    let status = response.status();
    let body = response.text().await.unwrap();
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{body}");
    let failure: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(failure["code"], "manager_ownership_stale", "{body}");
    assert_eq!(failure["retryable"], false, "{body}");
    assert!(!runtime.config.home.join(&plan.workspace.name).exists());
}
