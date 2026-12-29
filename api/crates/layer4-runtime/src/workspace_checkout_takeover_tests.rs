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
use tokio::time::{sleep, sleep_until, timeout, Duration, Instant};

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
) -> Instant {
    let request = authenticated_post(fixture, client, SANDBOX_OWNER_CHALLENGE_PATH).json(owner);
    // The receiver starts the lease during the challenge request.
    let challenge_started = Instant::now();
    let challenge: SandboxOwnerChallenge = request
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(&challenge.owner, owner);
    assert_eq!(challenge.valid_for_ms, SANDBOX_RECEIVER_LEASE_MS);
    let acknowledgement: SandboxOwnerAcknowledgement =
        authenticated_post(fixture, client, SANDBOX_OWNER_CONFIRM_PATH)
            .json(&SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            })
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
    assert_eq!(&acknowledgement.owner, owner);
    challenge_started
}

async fn with_owner_renewals<T>(
    fixture: &RecoveryFixture,
    client: &reqwest::Client,
    owner: &SandboxTransportOwner,
    mut challenge_started: Instant,
    work: impl Future<Output = T>,
) -> T {
    let renewal_interval = Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS / 3);
    tokio::pin!(work);
    loop {
        tokio::select! {
            biased;
            result = &mut work => return result,
            () = sleep_until(challenge_started + renewal_interval) => {}
        }
        let renewal = confirm(fixture, client, owner);
        tokio::pin!(renewal);
        challenge_started = tokio::select! {
            started = &mut renewal => started,
            result = &mut work => {
                // Finish an in-flight refresh before the fixture advances to another epoch.
                renewal.await;
                return result;
            }
        };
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
        .timeout(Duration::from_secs(10))
}

// Model the manager and receiver as independently scheduled peers.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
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
    let challenge_started = confirm(&runtime, &client, &initial_owner).await;
    let mut first = tokio::spawn(first.send());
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
                            Ok(0) => sleep(Duration::from_millis(5)).await,
                            other => panic!("unexpected checkout filter read: {other:?}"),
                        }
                    }
                    break pipe;
                }
                Err(error) => assert_eq!(error.kind(), ErrorKind::NotFound),
            }
            sleep(Duration::from_millis(5)).await;
        }
    };
    let mut filter = with_owner_renewals(
        &runtime,
        &client,
        &initial_owner,
        challenge_started,
        async {
            tokio::select! {
                filter = timeout(Duration::from_secs(5), wait_for_filter) => {
                    filter.expect("Git never reached its checkout filter")
                }
                response = &mut first => {
                    let response = response.unwrap().unwrap();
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
    let challenge_started = confirm(&runtime, &client, &successor).await;
    let response = with_owner_renewals(&runtime, &client, &successor, challenge_started, async {
        let stale = first.await.unwrap().unwrap();
        assert_eq!(
            stale.json::<serde_json::Value>().await.unwrap()["code"],
            "manager_ownership_stale"
        );
        replacement.send().await.unwrap()
    })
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

    timeout(Duration::from_secs(3), async {
        loop {
            match filter.read(&mut [0]) {
                Ok(0) => break,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    sleep(Duration::from_millis(10)).await;
                }
                other => panic!("unexpected checkout filter read: {other:?}"),
            }
        }
    })
    .await
    .expect("the checkout filter survived takeover");
    fs::rename(source, home.join("source-offline")).unwrap();
    let replay = initialize_request(&runtime, &client, &successor, 3, &plan);
    let challenge_started = confirm(&runtime, &client, &successor).await;
    let replay = with_owner_renewals(&runtime, &client, &successor, challenge_started, async {
        let response = replay.send().await.unwrap();
        let status = response.status();
        let body = response.text().await.unwrap();
        assert!(status.is_success(), "{status}: {body}");
        serde_json::from_str::<InitializeWorkspaceResponse>(&body).unwrap()
    })
    .await;
    assert_eq!(replay, result);
    assert_eq!(fs::read(published.join("setup.log")).unwrap(), b"setup\n");
}

#[tokio::test]
async fn checkout_without_owner_renewal_is_refused_after_lease_expiry() {
    let runtime = RecoveryFixture::new().await;
    runtime.bootstrap().await;
    let client = reqwest::Client::new();
    let owner = owner(&runtime, 1);
    confirm(&runtime, &client, &owner).await;
    // The lease starts before acknowledgement, so a full lease after it
    // guarantees expiry without assuming a particular handshake duration.
    sleep(Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS)).await;

    let plan = stage_request();
    let response = initialize_request(&runtime, &client, &owner, 2, &plan)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let body = response.text().await.unwrap();
    assert_eq!(status, reqwest::StatusCode::BAD_REQUEST, "{body}");
    let failure: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(failure["code"], "manager_ownership_stale", "{body}");
    assert_eq!(failure["retryable"], false, "{body}");
    assert!(!runtime.config.home.join(&plan.workspace.name).exists());
}
