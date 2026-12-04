use super::*;
use crate::custom_execution::{body, post, replay_providers};
use std::sync::atomic::Ordering;

async fn custom_capability(gateway: &EphemeralGateway) -> bool {
    let capabilities: serde_json::Value = Client::new()
        .get(format!("{}/v1/channel-capabilities", gateway.base))
        .bearer_auth("token-alice")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    capabilities["relay_authoring"]["custom_durable_execution_enabled"]
        .as_bool()
        .unwrap()
}

#[tokio::test]
async fn http_store_supports_durable_custom_creation_and_surfaces_write_failure() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let files = MountedSecrets::new();

    for replay in [true, false] {
        let mut command = files.command("127.0.0.1:0", &cma, &nyxid, &provider);
        command
            .env_remove("CMAEG_MONGODB_URI")
            .env_remove("CMAEG_MONGODB_DATABASE")
            .env_remove("CMAEG_MONGODB_AUTHORITY_MODE")
            .env_remove("CMAEG_NYXID_CLIENT_ID")
            .env_remove("CMAEG_NYXID_CLIENT_SECRET");
        if replay {
            command.env("CMAEG_PROVIDERS", replay_providers(&provider).to_string());
        }
        let gateway =
            EphemeralGateway::start(command, &files.dir.join(format!("http-{replay}.log"))).await;
        assert_eq!(
            custom_capability(&gateway).await,
            replay,
            "HTTP record store"
        );

        let created = post(&gateway.base, &body(true)).await;
        let status = created.status();
        let result: serde_json::Value = created.json().await.unwrap();
        if replay {
            assert_eq!(status, 201, "{result}");
            assert_eq!(result["definition"]["durable_custom_execution"], true);

            let records_before = cma.records().len();
            let writes_before = cma.writes.load(Ordering::SeqCst);
            cma.fail_put.store(true, Ordering::SeqCst);
            let mut request = body(true);
            request["record_id"] = uuid::Uuid::new_v4().to_string().into();
            let response = post(&gateway.base, &request).await;
            assert_eq!(response.status(), 503, "{}", response.text().await.unwrap());
            assert!(cma.writes.load(Ordering::SeqCst) > writes_before);
            assert_eq!(cma.records().len(), records_before);
            cma.fail_put.store(false, Ordering::SeqCst);
        } else {
            assert_eq!(status, 400, "{result}");
        }
        gateway.shutdown().await;
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn mongo_store_supports_durable_custom_creation() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let files = MountedSecrets::new();
    let mut command = files.command("127.0.0.1:0", &cma, &nyxid, &provider);
    let binary = std::path::Path::new(command.as_std().get_program());
    let database = database::DatabaseFixture::new(binary).await;
    database.configure(&mut command);
    command.env("CMAEG_PROVIDERS", replay_providers(&provider).to_string());
    let gateway = EphemeralGateway::start(command, &files.dir.join("mongo.log")).await;
    assert!(custom_capability(&gateway).await);

    let response = post(&gateway.base, &body(true)).await;
    let status = response.status();
    let result: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status, 201, "{result}");
    assert_eq!(result["definition"]["durable_custom_execution"], true);
    assert_eq!(cma.writes.load(Ordering::SeqCst), 0);

    gateway.shutdown().await;
    database
        .admin
        .database(&database.name)
        .drop()
        .await
        .unwrap();
}
