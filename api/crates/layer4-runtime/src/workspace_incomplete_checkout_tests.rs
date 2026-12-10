use super::{fixture, stage_request, RecoveryFixture};
use layer3_adapter::owner_protocol::{
    SandboxOwnerChallenge, SandboxOwnerConfirmation, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
    SANDBOX_OWNER_CHALLENGE_PATH, SANDBOX_OWNER_CONFIRM_PATH, SANDBOX_OWNER_HEADER,
};
use layer3_adapter::wire::v4::{InitializeWorkspaceResponse, INITIALIZE_WORKSPACE_PATH};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::Notify;
use tokio::time::{timeout, Duration};

#[derive(Default)]
struct Barrier {
    reached: Notify,
    joining: Notify,
    release: Notify,
}
static CHECKOUTS: LazyLock<Mutex<BTreeMap<PathBuf, Arc<Barrier>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

pub(in crate::workspace_source) async fn before_identity_marker(path: &Path) {
    let barrier = CHECKOUTS.lock().unwrap().get(path).cloned();
    if let Some(barrier) = barrier {
        barrier.reached.notify_one();
        barrier.release.notified().await;
        CHECKOUTS.lock().unwrap().remove(path);
    }
}

pub(crate) fn joining_writer(path: &Path) {
    if let Some(barrier) = CHECKOUTS.lock().unwrap().get(path) {
        barrier.joining.notify_one();
    }
}

pub(super) async fn confirm(fixture: &RecoveryFixture, epoch: u64) -> SandboxTransportOwner {
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: serde_json::from_value(
            fixture.envelope(2, 2, ())["provenance"]["runtime"].clone(),
        )
        .unwrap(),
        instance_id: format!("member-{epoch}"),
        epoch,
    };
    let reply = fixture
        .post(
            SANDBOX_OWNER_CHALLENGE_PATH,
            &serde_json::to_value(&owner).unwrap(),
        )
        .await;
    assert!(reply.status().is_success());
    let challenge: SandboxOwnerChallenge = reply.json().await.unwrap();
    let reply = fixture
        .post(
            SANDBOX_OWNER_CONFIRM_PATH,
            &serde_json::to_value(SandboxOwnerConfirmation {
                owner: owner.clone(),
                nonce: challenge.nonce,
            })
            .unwrap(),
        )
        .await;
    assert!(
        reply.status().is_success(),
        "{}",
        reply.text().await.unwrap()
    );
    owner
}

pub(super) fn initialize(
    fixture: &RecoveryFixture,
    envelope: &serde_json::Value,
    owner: &SandboxTransportOwner,
) -> reqwest::RequestBuilder {
    reqwest::Client::new()
        .post(format!(
            "http://{}{INITIALIZE_WORKSPACE_PATH}",
            fixture.address
        ))
        .header("x-cma-runtime-token", "1".repeat(64))
        .header(SANDBOX_OWNER_HEADER, owner.header().unwrap())
        .json(envelope)
}

#[tokio::test]
async fn incomplete_checkout_recovers_under_successor_after_materializer_joins() {
    let fixture_http = RecoveryFixture::new().await;
    fixture_http.bootstrap().await;
    let home = &fixture_http.config.home;
    let source = fixture(home);
    let mut plan = stage_request();
    plan.setup.commands.clear();
    plan.workspace.source = layer3_adapter::WorkspaceSource::Clone {
        url: source.to_string_lossy().into_owned(),
        reference: Some("trunk".into()),
    };
    let stage = home.join(".cma/staging").join(&plan.rt_op_id);
    let checkout = stage.join("checkout").join(&plan.workspace.name);
    let paused = Arc::new(Barrier::default());
    CHECKOUTS
        .lock()
        .unwrap()
        .insert(checkout.clone(), paused.clone());
    let _sweep = crate::supervisor::Supervisor::pause_workspace_sweep_for_test(home);
    let old = confirm(&fixture_http, 1).await;
    let first = initialize(&fixture_http, &fixture_http.envelope(2, 2, &plan), &old);
    let first = tokio::spawn(first.send());
    timeout(Duration::from_secs(10), paused.reached.notified())
        .await
        .expect("real clone reached the pre-marker barrier");
    assert_eq!(
        std::fs::read(checkout.join("README.md")).unwrap(),
        b"fixture\n"
    );
    assert!(!checkout.join(".git/info/cma-workspace-id").exists());
    assert!(!stage.join("stage.json").exists());
    let next = confirm(&fixture_http, 2).await;
    let stale = first.await.unwrap().unwrap();
    assert_eq!(
        stale.json::<serde_json::Value>().await.unwrap()["code"],
        "manager_ownership_stale"
    );

    // An unrelated directory at the private name is also disposable. Only the
    // exact private name may move. Keep the displaced original as a witness.
    let original = home.join("displaced-original");
    std::fs::rename(&checkout, &original).unwrap();
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    std::fs::write(checkout.join("foreign"), b"untouched").unwrap();
    let envelope = fixture_http.envelope(3, 2, &plan);
    let mut retry = tokio::spawn(initialize(&fixture_http, &envelope, &next).send());
    let early = timeout(Duration::from_secs(15), async {
        tokio::select! {
            reply = &mut retry => Some(reply),
            () = paused.joining.notified() => None,
        }
    })
    .await
    .expect("successor must reach the writer join or return a response");
    let joined_before_isolation = early.is_none() && checkout.join("foreign").is_file();
    paused.release.notify_one();
    let reply = match early {
        Some(reply) => reply,
        None => timeout(Duration::from_secs(15), retry).await.unwrap(),
    }
    .unwrap()
    .unwrap();
    let status = reply.status();
    let body = reply.text().await.unwrap();
    assert!(
        status.is_success(),
        "successor must publish the interrupted Workspace: {status} {body}"
    );
    assert!(
        joined_before_isolation,
        "a predecessor writer was still unjoined"
    );
    let receipt: InitializeWorkspaceResponse = serde_json::from_str(&body).unwrap();
    assert_eq!(
        receipt.receipt.workspace.workspace_id,
        plan.workspace.workspace_id
    );
    assert_eq!(
        std::fs::read(home.join("notes/README.md")).unwrap(),
        b"fixture\n"
    );
    let isolated: Vec<_> = std::fs::read_dir(home.join(".trash"))
        .unwrap()
        .flatten()
        .filter(|entry| entry.path().join("foreign").exists())
        .collect();
    assert_eq!(isolated.len(), 1);
    assert_eq!(
        std::fs::read(isolated[0].path().join("foreign")).unwrap(),
        b"untouched"
    );
    assert_eq!(
        std::fs::read(original.join("README.md")).unwrap(),
        b"fixture\n"
    );
    std::fs::rename(&source, home.join("source-offline")).unwrap();
    let next = confirm(&fixture_http, 2).await;
    let replay = initialize(&fixture_http, &envelope, &next)
        .send()
        .await
        .unwrap();
    assert!(replay.status().is_success());
    assert_eq!(
        replay.json::<InitializeWorkspaceResponse>().await.unwrap(),
        receipt
    );
}
