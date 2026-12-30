use super::{fixture, git, stage_request, RecoveryFixture};
use cma_runtime_wire::owner_protocol::{
    SandboxOwnerChallenge, SandboxOwnerConfirmation, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
    SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER,
    SANDBOX_RECEIVER_LEASE_MS,
};
use cma_runtime_wire::wire::v4::{InitializeWorkspaceResponse, INITIALIZE_WORKSPACE_PATH};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tokio::time::{sleep, timeout, Duration};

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

async fn confirm(fixture: &RecoveryFixture, epoch: u64) -> SandboxTransportOwner {
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: serde_json::from_value(
            fixture.envelope(2, 2, ())["provenance"]["runtime"].clone(),
        )
        .unwrap(),
        instance_id: format!("member-{epoch}"),
        epoch,
    };
    let challenge: SandboxOwnerChallenge = fixture
        .post(
            SANDBOX_OWNER_CHALLENGE_PATH,
            &serde_json::to_value(&owner).unwrap(),
        )
        .await
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    fixture
        .post(
            SANDBOX_OWNER_CONFIRM_PATH,
            &serde_json::to_value(SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            })
            .unwrap(),
        )
        .await
        .error_for_status()
        .unwrap();
    owner
}

// A loaded runner can take longer than one Sandbox lease to finish Git.
// Refresh only the current epoch while the request runs, without retrying it.
async fn with_renewals<T>(
    runtime: &RecoveryFixture,
    owner: &SandboxTransportOwner,
    operation: impl std::future::Future<Output = T>,
) -> T {
    let mut operation = std::pin::pin!(operation);
    loop {
        tokio::select! {
            result = &mut operation => return result,
            _ = sleep(Duration::from_millis(SANDBOX_RECEIVER_LEASE_MS / 3)) => {
                assert_eq!(confirm(runtime, owner.epoch).await, *owner);
            }
        }
    }
}

#[tokio::test]
async fn takeover_during_locked_git_checkout_retries_and_replays_once() {
    let runtime = RecoveryFixture::new().await;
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
    plan.workspace.source = cma_runtime_wire::workspace::WorkspaceSource::Clone {
        url: source.to_string_lossy().into_owned(),
        reference: Some("trunk".into()),
    };
    let stage = home.join(".cma/staging").join(&plan.rt_op_id);
    let checkout = stage.join("checkout").join(&plan.workspace.name);
    let published = home.join(&plan.workspace.name);
    let request = |owner: &SandboxTransportOwner, fence| {
        reqwest::Client::new()
            .post(format!(
                "http://{}{INITIALIZE_WORKSPACE_PATH}",
                runtime.address
            ))
            .header("x-cma-runtime-token", "1".repeat(64))
            .header(SANDBOX_OWNER_HEADER, owner.header().unwrap())
            .json(&runtime.envelope(fence, 2, &plan))
            .timeout(Duration::from_secs(10))
    };
    *HOLD.lock().unwrap() = Some(checkout.clone());
    let original_owner = confirm(&runtime, 1).await;
    let first = tokio::spawn(request(&original_owner, 2).send());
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
            assert!(
                !first.is_finished(),
                "checkout ended before the filter started"
            );
            sleep(Duration::from_millis(5)).await;
        }
    };
    let mut filter = with_renewals(
        &runtime,
        &original_owner,
        timeout(Duration::from_secs(5), wait_for_filter),
    )
    .await
    .expect("Git never reached its checkout filter");
    let original = fs::File::open(&checkout).unwrap();
    assert!(checkout.join(".git/index.lock").is_file());
    assert_eq!(fs::read(checkout.join("README.md")).unwrap(), b"fixture\n");
    assert!(!checkout.join(".git/info/cma-workspace-id").exists());
    assert!(!stage.join("stage.json").exists());
    assert!(!published.exists());

    let successor = confirm(&runtime, 2).await;
    let response = with_renewals(&runtime, &successor, async {
        let stale = first.await.unwrap().unwrap();
        assert_eq!(
            stale.json::<serde_json::Value>().await.unwrap()["code"],
            "manager_ownership_stale"
        );
        request(&successor, 3).send().await.unwrap()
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
    let replay = request(&confirm(&runtime, 2).await, 3)
        .send()
        .await
        .unwrap()
        .json::<InitializeWorkspaceResponse>()
        .await
        .unwrap();
    assert_eq!(replay, result);
    assert_eq!(fs::read(published.join("setup.log")).unwrap(), b"setup\n");
}
