use super::{fixture, incomplete_checkout, stage_request, RecoveryFixture};
use crate::workspace_source::staging;
use layer3_adapter::WorkspaceSource;
use std::fs;
use tokio::sync::oneshot;

#[tokio::test]
async fn incomplete_checkout_restart_between_isolation_and_materialization() {
    let mut runtime = RecoveryFixture::new().await;
    runtime.bootstrap().await;
    let home = runtime.config.home.clone();
    let _sweep = crate::supervisor::Supervisor::pause_workspace_sweep_for_test(&home);
    let source = fixture(&home);
    let mut request = stage_request();
    request.setup.commands.clear();
    request.workspace.source = WorkspaceSource::Clone {
        url: source.to_string_lossy().into_owned(),
        reference: Some("trunk".into()),
    };
    let dir = home.join(".cma/staging").join(&request.rt_op_id);
    let checkout = dir.join("checkout").join(&request.workspace.name);
    // Seed the on-disk state of a writer that stopped before the first marker.
    staging::prepare_checkpoint(&runtime.config, &request)
        .await
        .unwrap();
    fs::remove_file(dir.join("stage.json")).unwrap();
    fs::remove_file(checkout.join(".git/info/cma-workspace-id")).unwrap();
    fs::write(checkout.join("partial"), b"before restart").unwrap();

    {
        let (moved, observed) = oneshot::channel();
        let attempt = staging::begin(&runtime.config, &request, |_| async {
            staging::isolate_incomplete(&runtime.config, &request)?;
            moved.send(()).unwrap();
            std::future::pending().await
        });
        tokio::select! {
            _ = attempt => panic!("materialization ran past its isolation barrier"),
            signal = observed => signal.unwrap(),
        }
    }
    assert!(!checkout.exists());
    assert!(!home.join("notes").exists());
    assert!(dir.join("intent.json").is_file());
    assert!(!dir.join("stage.json").exists());
    let isolated = fs::read_dir(home.join(".trash"))
        .unwrap()
        .map(|entry| entry.unwrap().path().join("partial"))
        .filter(|file| file.is_file())
        .collect::<Vec<_>>();
    assert_eq!(isolated.len(), 1);
    assert_eq!(fs::read(&isolated[0]).unwrap(), b"before restart");

    runtime.restart().await;
    runtime.restore_credentials().await;
    let owner = incomplete_checkout::confirm(&runtime, 1).await;
    let envelope = runtime.envelope(3, 3, &request);
    let response = incomplete_checkout::initialize(&runtime, &envelope, &owner)
        .send()
        .await
        .unwrap();
    if std::process::id() != 1 {
        // A restarted non-supervising process cannot establish writer absence.
        assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(
            response.json::<serde_json::Value>().await.unwrap()["code"],
            "workspace_cleanup_unconfirmed"
        );
        assert!(!home.join("notes").exists());
        assert!(!dir.join("stage.json").exists());
        return;
    }
    assert!(
        response.status().is_success(),
        "{}",
        response.text().await.unwrap()
    );
    assert_eq!(
        fs::read(home.join("notes/README.md")).unwrap(),
        b"fixture\n"
    );
    assert!(!home.join("notes/partial").exists());
    assert_eq!(fs::read(&isolated[0]).unwrap(), b"before restart");
}
