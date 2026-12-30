use std::{process::Stdio, time::Duration};

use layer2_core::{DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID};
use serde_json::{json, Value};

use super::{
    ChildListener, doc, get, Document, Fixture, Instant, Router, StatusCode, TcpListener,
};

mod guild_events;
mod guild_shares;
mod identity;
mod service;

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn composed_http_create_and_get_use_default_tokio_stack() {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(Box::pin(exercise_composed_http()));
}

fn production_binary() -> std::ffi::OsString {
    std::env::var_os("CMA_E1_PRODUCTION_BIN")
        .or_else(|| std::env::var_os("NEXTEST_BIN_EXE_cma"))
        .unwrap_or_else(|| {
            // Cargo builds this profile's executable alongside its test targets.
            let test = std::env::current_exe().unwrap();
            let profile = test.parent().unwrap().parent().unwrap();
            profile
                .join(format!("cma{}", std::env::consts::EXE_SUFFIX))
                .into_os_string()
        })
}

async fn exercise_composed_http() {
    let fixture = Box::pin(Fixture::start(0, false)).await;
    let sandboxes = fixture.db.collection::<Document>("sandboxes");
    assert_eq!(sandboxes.count_documents(doc! {}).await.unwrap(), 0);

    // Keep provider work pending while checking the initial operation and event.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let inventory_addr = listener.local_addr().unwrap().to_string();
    let identity_origin = format!("http://{inventory_addr}");
    let inventory = Router::new().fallback_service(
        get(|path: axum::extract::OriginalUri| async move {
            let path = path.path();
            assert!(
                path == "/version" || path.starts_with("/apis/"),
                "unexpected provider route: {path}"
            );
            if path.ends_with("/sandboxes") {
                std::future::pending::<()>().await;
            }
            axum::Json(super::inventory_stub::provider_response(path))
        })
        .post(|path: axum::extract::OriginalUri| async move {
            assert_eq!(
                path.path(),
                "/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/fixture/sandboxtemplates"
            );
            std::future::pending::<StatusCode>().await
        }),
    );
    let upstream = identity::routes(&identity_origin).merge(inventory);
    let provider = tokio::spawn(async move { axum::serve(listener, upstream).await.unwrap() });

    let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
    let bind = reservation.address.to_string();
    let origin = format!("http://{bind}");
    let started = Instant::now();
    let mut child = fixture
        .configured_command(production_binary(), &bind, &inventory_addr, "isolated")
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
    super::until_ready_with_budget(
        &super::http(),
        &origin,
        "/readyz",
        &mut child,
        started,
        Duration::from_secs(20),
    )
    .await;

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
    // Dispatch and route selection commit separately after admission. Wait
    // for both worker writes before comparing the entire row across GET.
    let row = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Some(row) = sandboxes
                .find_one(doc! {
                    "_id": id,
                    "op_create_allocation_dispatch": {"$exists": true},
                    "runtime_routing_progress_guard": 1_i64,
                })
                .await
                .unwrap()
            {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("allocation dispatch and routing did not settle");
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
