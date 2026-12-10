use super::{root, stage_request, staging, PathBuf, WorkspaceSource};
use crate::config::RuntimeConfig;
use layer3_adapter::wire::v4::InitializeWorkspacePayload;
use std::io::Write;
use std::sync::{Arc, Mutex};

use axum::{extract::Request, response::IntoResponse, routing::get, Json, Router};

struct Repository {
    root: PathBuf,
    reference: Arc<Mutex<String>>,
    reads: Arc<Mutex<Vec<String>>>,
    server: tokio::task::JoinHandle<()>,
}

impl Repository {
    async fn serve(config: &mut RuntimeConfig) -> Self {
        let root = PathBuf::from("/tmp").join(format!("cma-pin-{}", uuid::Uuid::new_v4().simple()));
        let proxy = crate::github_proxy::configuration(
            &root,
            &mut Default::default(),
            Some(&crate::config::ProxyConfig {
                role: "platform",
                bind: "127.0.0.1:9092".parse().unwrap(),
                upstream: "http://127.0.0.1:9093".into(),
            }),
        )
        .unwrap()
        .unwrap();
        std::fs::create_dir_all(proxy.socket().parent().unwrap()).unwrap();
        let listener = tokio::net::UnixListener::bind(proxy.socket()).unwrap();
        config.github_proxy = Some(proxy);
        let reference = Arc::new(Mutex::new("a".repeat(40)));
        let reads = Arc::new(Mutex::new(Vec::new()));
        let current = reference.clone();
        let requests = reads.clone();
        let app = Router::new().fallback(get(move |request: Request| {
            let reference = current.lock().unwrap().clone();
            requests.lock().unwrap().push(request.uri().to_string());
            async move {
                let path = request.uri().path();
                if path.ends_with("/commits") {
                    return Json(serde_json::json!([{ "sha": reference }])).into_response();
                }
                if let Some((_, commit)) = path.split_once("/zipball/") {
                    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
                    zip.start_file(
                        "project/retained-work",
                        zip::write::SimpleFileOptions::default(),
                    )
                    .unwrap();
                    zip.write_all(if commit == "a".repeat(40) {
                        b"original work"
                    } else {
                        b"moved source"
                    })
                    .unwrap();
                    return zip.finish().unwrap().into_inner().into_response();
                }
                Json(serde_json::json!({ "default_branch": "main" })).into_response()
            }
        }));
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Self {
            root,
            reference,
            reads,
            server,
        }
    }
}

impl Drop for Repository {
    fn drop(&mut self) {
        self.server.abort();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn snapshot_request() -> InitializeWorkspacePayload {
    let mut request = stage_request();
    request.workspace.source = WorkspaceSource::RepositorySnapshot {
        url: "https://github.com/example/project".into(),
        reference: Some("main".into()),
    };
    request
}

#[tokio::test]
async fn v4_workspace_snapshot_replay_preserves_resolved_source() {
    use std::os::unix::fs::MetadataExt;

    let home = root("v4-snapshot-replay");
    let mut config = RuntimeConfig::for_test(home.clone());
    let repository = Repository::serve(&mut config).await;
    let request = snapshot_request();
    let checkpoint = staging::prepare_checkpoint(&config, &request)
        .await
        .unwrap();
    drop(checkpoint);
    let checkout = home
        .join(".cma/staging")
        .join(&request.rt_op_id)
        .join("checkout/notes");
    let inode = checkout.metadata().unwrap().ino();
    *repository.reference.lock().unwrap() = "b".repeat(40);
    repository.reads.lock().unwrap().clear();

    let prepared = staging::prepare(&config, &request).await.unwrap();
    let staged_pin = checkout.join(".git/info/cma-source-commit");
    std::fs::write(&staged_pin, "b".repeat(40)).unwrap();
    assert_eq!(
        prepared.publish().unwrap_err().code,
        "workspace_stage_invalid"
    );
    let published = home.join("notes");
    assert!(!published.exists());
    std::fs::write(&staged_pin, "a".repeat(40)).unwrap();

    // Model a crash after the rename and before recording publication.
    crate::fs_durability::rename_noreplace(&checkout, &published).unwrap();
    let published_pin = published.join(".git/info/cma-source-commit");
    std::fs::write(&published_pin, "b".repeat(40)).unwrap();
    let Err(error) = staging::prepare(&config, &request).await else {
        panic!("recovery accepted a different source commit after the rename");
    };
    assert_eq!(error.code, "workspace_stage_invalid");
    assert_eq!(published.metadata().unwrap().ino(), inode);
    std::fs::write(&published_pin, "a".repeat(40)).unwrap();
    let receipt = staging::prepare(&config, &request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    assert_eq!(receipt.workspace.source_commit, Some("a".repeat(40)));
    assert_eq!(published.metadata().unwrap().ino(), inode);
    assert_eq!(
        std::fs::read(published.join("retained-work")).unwrap(),
        b"original work"
    );
    let replay = staging::prepare(&config, &request)
        .await
        .unwrap()
        .publish()
        .unwrap();
    assert_eq!(replay, receipt);
    let mut changed = request;
    changed.workspace.source = WorkspaceSource::RepositorySnapshot {
        url: "https://github.com/example/project".into(),
        reference: Some("changed".into()),
    };
    assert!(staging::prepare(&config, &changed).await.is_err());
    assert!(repository.reads.lock().unwrap().is_empty());
    assert_eq!(published.metadata().unwrap().ino(), inode);
    std::fs::remove_dir_all(home).unwrap();
}

#[tokio::test]
async fn v4_workspace_snapshot_without_valid_checkout_evidence_refuses_replay() {
    for evidence in [
        "missing",
        "malformed",
        "oversized",
        "symlink",
        "directory",
        "unmarked",
        "different",
        "explicit-public",
    ] {
        let home = root(&format!("v4-snapshot-{evidence}"));
        let mut config = RuntimeConfig::for_test(home.clone());
        let repository = Repository::serve(&mut config).await;
        let mut request = snapshot_request();
        let checkpoint = staging::prepare_checkpoint(&config, &request)
            .await
            .unwrap();
        drop(checkpoint);
        let directory = home.join(".cma/staging").join(&request.rt_op_id);
        let checkout = directory.join("checkout/notes");
        let info = checkout.join(".git/info");
        let pin = info.join("cma-source-commit");
        let checkpoint_path = directory.join("stage.json");
        if evidence != "explicit-public" {
            std::fs::remove_file(&pin).unwrap();
        }
        match evidence {
            "missing" => (),
            "malformed" => std::fs::write(&pin, "main").unwrap(),
            "different" => std::fs::write(&pin, "b".repeat(40)).unwrap(),
            "oversized" => std::fs::write(&pin, "a".repeat(65)).unwrap(),
            "symlink" => {
                let target = home.join("other-pin");
                std::fs::write(&target, "a".repeat(40)).unwrap();
                std::os::unix::fs::symlink(target, &pin).unwrap();
            }
            "directory" => std::fs::create_dir(&pin).unwrap(),
            "unmarked" => {
                std::fs::write(&pin, "a".repeat(40)).unwrap();
                std::fs::remove_file(info.join("cma-workspace-id")).unwrap();
            }
            "explicit-public" => {
                use sha2::{Digest, Sha256};

                // Seed the durable state of a public snapshot without fetching
                // an external archive. Both saved pins agree with each other.
                request.workspace.source = WorkspaceSource::PublicRepositorySnapshot {
                    url: "https://github.com/example/project".into(),
                    commit: "b".repeat(40),
                };
                let digest = format!(
                    "{:x}",
                    Sha256::digest(serde_json::to_vec(&request).unwrap())
                );
                for path in [directory.join("intent.json"), checkpoint_path.clone()] {
                    let mut record: serde_json::Value =
                        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                    record["request_sha256"] = serde_json::json!(digest);
                    std::fs::write(path, serde_json::to_vec(&record).unwrap()).unwrap();
                }
            }
            _ => unreachable!(),
        }
        repository.reads.lock().unwrap().clear();
        let saved = std::fs::read(&checkpoint_path).unwrap();
        let checkpoint_states: &[bool] = if matches!(evidence, "different" | "explicit-public") {
            &[true]
        } else {
            &[true, false]
        };
        for &checkpoint_present in checkpoint_states {
            if !checkpoint_present {
                std::fs::remove_file(&checkpoint_path).unwrap();
            }
            let Err(error) = staging::prepare(&config, &request).await else {
                panic!("recovery accepted {evidence} checkout evidence (checkpoint: {checkpoint_present})");
            };
            if evidence == "explicit-public" {
                assert_eq!(error.code, "repository_source_invalid");
            }
            if checkpoint_present {
                assert_eq!(
                    std::fs::read(&checkpoint_path).unwrap(),
                    saved,
                    "{evidence}"
                );
            } else {
                assert!(!checkpoint_path.exists(), "{evidence}");
            }
            assert!(!home.join("notes").exists(), "{evidence}");
            assert!(!checkout.join("setup.log").exists(), "{evidence}");
            assert!(repository.reads.lock().unwrap().is_empty(), "{evidence}");
            assert_eq!(
                std::fs::read(checkout.join("retained-work")).unwrap(),
                b"original work",
                "{evidence}"
            );
        }
        std::fs::remove_dir_all(home).unwrap();
    }
}
