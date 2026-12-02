use std::{process::Stdio, time::Duration};

use layer2_core::{DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID};
use serde_json::{json, Value};

use super::{
    bind_test_address, doc, get, Document, Fixture, Instant, Router, StatusCode, TcpListener,
};

mod identity;

const CHILD: &str = "CMA_E1_DEFAULT_STACK_CHILD";

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn composed_http_create_and_get_use_default_tokio_stack() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    if std::env::var_os(CHILD).is_some() {
        assert!(std::env::var_os("RUST_MIN_STACK").is_none());
        // Keep both serving and its connection tasks on Tokio workers.
        let serving = runtime.spawn(Box::pin(crate::startup::serve()));
        runtime.block_on(serving).unwrap().unwrap();
    } else {
        runtime.block_on(Box::pin(exercise_composed_http()));
    }
}

async fn exercise_composed_http() {
    let fixture = Box::pin(Fixture::start(0, false)).await;
    let sandboxes = fixture.db.collection::<Document>("sandboxes");
    assert_eq!(sandboxes.count_documents(doc! {}).await.unwrap(), 0);

    // Keep recovery work from claiming the newly admitted Sandbox while its
    // initial operation and Created event are being checked.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let inventory_addr = listener.local_addr().unwrap().to_string();
    let identity_origin = format!("http://{inventory_addr}");
    let inventory =
        Router::new().fallback_service(get(|path: axum::extract::OriginalUri| async move {
            assert!(path.path().starts_with("/apis/"));
            if path.path().ends_with("/sandboxes") {
                std::future::pending::<()>().await;
            }
            axum::Json(json!({
                "apiVersion": "v1", "kind": "List", "metadata": {}, "items": [],
            }))
        }));
    let upstream = identity::routes(&identity_origin).merge(inventory);
    let provider = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });

    let bind = bind_test_address();
    let origin = format!("http://{bind}");
    let started = Instant::now();
    let binary = std::env::current_exe().unwrap().into_os_string();
    let module = module_path!().split_once("::").unwrap().1;
    let selector = format!("{module}::composed_http_create_and_get_use_default_tokio_stack");
    let mut child = fixture
        .configured_command(binary, &bind, &inventory_addr, "isolated")
        .args(["--exact", &selector, "--ignored", "--nocapture"])
        .env(CHILD, "1")
        .env_remove("RUST_MIN_STACK")
        .env("CHRONO_AUTH_MODE", "provider")
        .env("CHRONO_NYXID_BASE_URL", &identity_origin)
        .env(
            "CHRONO_NYXID_PUBLIC_URL",
            "https://identity.fixture.example",
        )
        .env("CHRONO_NYXID_CLIENT_ID", "synthetic-client")
        .env("CHRONO_NYXID_CLIENT_SECRET", "synthetic-value")
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    super::until_ready(&super::http(), &origin, "/readyz", &mut child, started).await;

    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    identity::sign_in(&http, &origin).await;
    let response = http
        .post(format!("{origin}/api/v1/sandboxes"))
        .bearer_auth(identity::ACCESS_TOKEN)
        .header("Idempotency-Key", "composed-http-default-stack")
        .json(&json!({
            "sandbox_profile": {
                "id": DEFAULT_SANDBOX_PROFILE_ID,
                "revision": DEFAULT_PROFILE_REVISION,
            },
            "name": "default-stack",
        }))
        .send()
        .await
        .unwrap();
    let status = response.status();
    let created: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().unwrap();
    let row = sandboxes.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert_eq!(row.get_str("status").unwrap(), "provisioning");
    assert_eq!(row.get_str("owner").unwrap(), "fixture-owner");
    let lease = row.get_document("op_lease").unwrap();
    assert_eq!(lease.get_str("op_kind").unwrap(), "provision_sandbox");
    assert_eq!(lease.get_i64("op_fence").unwrap(), 1);
    assert_eq!(sandboxes.count_documents(doc! {}).await.unwrap(), 1);
    let events = fixture.db.collection::<Document>("sandbox_events");
    assert_eq!(
        events
            .count_documents(doc! {"sandbox_id": id})
            .await
            .unwrap(),
        1
    );
    let event = events
        .find_one(doc! {"sandbox_id": id, "seq": 1_i64})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        event
            .get_document("record")
            .unwrap()
            .get_document("kind")
            .unwrap()
            .get_str("type")
            .unwrap(),
        "created"
    );

    let response = http
        .get(format!("{origin}/api/v1/sandboxes/{id}"))
        .bearer_auth(identity::ACCESS_TOKEN)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let detail: Value = response.json().await.unwrap();
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["id"], id);
    assert_eq!(detail["owner"], "fixture-owner");
    assert_eq!(detail["status"], "provisioning");
    assert_eq!(
        sandboxes.find_one(doc! {"_id": id}).await.unwrap(),
        Some(row)
    );

    child.kill().await.unwrap();
    provider.abort();
    assert!(provider.await.unwrap_err().is_cancelled());
    fixture.cleanup().await;
}
