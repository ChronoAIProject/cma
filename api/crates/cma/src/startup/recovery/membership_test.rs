use super::tests::mongo::{ChildListener, http, until_ready, Fixture};
use super::*;
use axum::{http::Uri, Json};
use mongodb::{bson::Document, options::ReadConcern};
use reqwest::StatusCode;
use tokio::{
    io::AsyncWriteExt as _,
    net::TcpStream,
    sync::{mpsc, oneshot},
    task::JoinSet,
};

async fn assert_preflight_held(
    attempts: &mut mpsc::Receiver<oneshot::Sender<()>>,
    client: &reqwest::Client,
    origin: &str,
    db: &mongodb::Database,
) {
    let release = attempts
        .recv()
        .await
        .expect("provider preflight must start");
    for (path, expected) in [
        ("/livez", StatusCode::OK),
        ("/readyz", StatusCode::SERVICE_UNAVAILABLE),
        ("/ready", StatusCode::SERVICE_UNAVAILABLE),
        ("/api/v1/sandboxes", StatusCode::SERVICE_UNAVAILABLE),
    ] {
        let response = client.get(format!("{origin}{path}")).send().await.unwrap();
        assert_eq!(
            response.status(),
            expected,
            "{path} during provider preflight"
        );
    }
    // A peer selects placement from live membership, independently of HTTP readiness.
    let live = db
        .collection::<Document>("cma_agent_manager_members")
        .find_one(doc! {
            "draining": false,
            "$expr": { "$gt": ["$expires_at", "$$NOW"] },
        })
        .selection_criteria(ReadPreference::Primary.into())
        .read_concern(ReadConcern::majority())
        .await
        .unwrap();
    assert!(
        live.is_none(),
        "an unverified generation advertised membership"
    );
    release.send(()).unwrap();
}

pub(super) async fn expired_mongo_membership_recovers_while_pool_work_is_held() {
    let fixture = Fixture::start(0, false).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let inventory = listener.local_addr().unwrap();
    let (entered, mut attempts) = mpsc::channel(1);
    let provider = Router::new().fallback(move |uri: Uri| {
        let entered = entered.clone();
        async move {
            // This discovery call occurs once per generation, before the
            // serving client can send native Sandbox requests.
            if uri.path() == "/apis/extensions.agents.x-k8s.io/v1beta1" {
                let (release, held) = oneshot::channel();
                entered.send(release).await.unwrap();
                held.await.unwrap();
            }
            Json(tests::mongo::inventory_stub::provider_response(uri.path()))
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let (proxy_addr, online, forwarder) = mongo_proxy(&fixture.uri).await;
    let mut proxy_uri = url::Url::parse(&fixture.uri).unwrap();
    proxy_uri.set_host(Some("127.0.0.1")).unwrap();
    proxy_uri.set_port(Some(proxy_addr.port())).unwrap();

    let barrier = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let reservation = ChildListener::reserve(std::net::Ipv4Addr::LOCALHOST.into());
    let bind = reservation.address.to_string();
    let origin = format!("http://{bind}");
    let started = Instant::now();
    let mut process = fixture
        .command(&bind, &inventory.to_string(), "isolated")
        .env(
            "CMA_E1_TEST_POOL_BARRIER",
            barrier.local_addr().unwrap().to_string(),
        )
        .env("CHRONO_MONGODB_URI", proxy_uri.as_str())
        .stderr(std::process::Stdio::inherit())
        .spawn()
        .unwrap();
    let pid = process.id().unwrap();
    let client = http();
    let (mut held_pool, _) = timeout(Duration::from_secs(10), async {
        assert_preflight_held(&mut attempts, &client, &origin, &fixture.db).await;
        barrier.accept().await
    })
    .await
    .unwrap()
    .unwrap();
    until_ready(&client, &origin, "/readyz", &mut process, started).await;
    let members = fixture
        .db
        .collection::<Document>("cma_agent_manager_members");
    let original = members.find_one(doc! {}).await.unwrap().unwrap();
    let original_id = original.get("_id").unwrap();
    let original_expiry = *original.get_datetime("expires_at").unwrap();
    online.send_replace(false);
    let now = timeout(Duration::from_secs(30), async {
        let mut withdrawn = false;
        let mut expiry = original_expiry;
        loop {
            assert!(
                process.try_wait().unwrap().is_none(),
                "temporary expiry terminated the process"
            );
            let response = client.get(format!("{origin}/readyz")).send().await.unwrap();
            let status = response.status();
            if response.json::<serde_json::Value>().await.unwrap()["reason"] == "startup" {
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                withdrawn = true;
            }
            if withdrawn {
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                assert_eq!(
                    client
                        .get(format!("{origin}/ready"))
                        .send()
                        .await
                        .unwrap()
                        .status(),
                    StatusCode::SERVICE_UNAVAILABLE
                );
                let now = dependency::profile::clock(&fixture.db).await;
                if let Some(row) = members
                    .find_one(doc! {"_id": original_id})
                    .selection_criteria(ReadPreference::Primary.into())
                    .read_concern(ReadConcern::majority())
                    .await
                    .unwrap()
                {
                    expiry = expiry.max(*row.get_datetime("expires_at").unwrap());
                }
                if now >= expiry {
                    break now;
                }
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("membership must expire and withdraw the generation within the outage budget");
    assert!(now >= original_expiry);
    assert_eq!(
        client
            .get(format!("{origin}/livez"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    online.send_replace(true);
    assert_eq!(
        client
            .get(format!("{origin}/ready"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    held_pool.write_all(b"1").await.unwrap();
    let (mut replacement_pool, _) = timeout(Duration::from_secs(25), async {
        assert_preflight_held(&mut attempts, &client, &origin, &fixture.db).await;
        barrier.accept().await
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "replacement pool barrier timed out (child status: {:?})",
            process.try_wait().unwrap()
        )
    })
    .unwrap();
    replacement_pool.write_all(b"1").await.unwrap();
    until_ready(&client, &origin, "/readyz", &mut process, Instant::now()).await;
    assert_eq!(process.id(), Some(pid));
    let replacement = members
        .find_one(doc! {"_id":{"$ne":original_id}})
        .await
        .unwrap()
        .expect("replacement membership has a fresh identity");
    assert!(replacement.get_datetime("expires_at").unwrap() > &now);
    process.kill().await.unwrap();
    forwarder.abort();
    server.abort();
    fixture.cleanup().await;
}

async fn mongo_proxy(uri: &str) -> (SocketAddr, watch::Sender<bool>, tokio::task::JoinHandle<()>) {
    let direct = url::Url::parse(uri).unwrap();
    let backend = (
        direct.host_str().unwrap().to_owned(),
        direct.port().unwrap(),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (online, state) = watch::channel(true);
    let forwarder = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                client = listener.accept() => {
                    let (mut client, _) = client.unwrap();
                    let mut state = state.clone();
                    if *state.borrow() {
                        let backend = backend.clone();
                        connections.spawn(async move {
                            let mut server = TcpStream::connect(backend).await.unwrap();
                            tokio::select! {
                                biased;
                                _ = state.wait_for(|online| !*online) => (),
                                _ = tokio::io::copy_bidirectional(&mut client, &mut server) => (),
                            }
                        });
                    }
                }
                _ = connections.join_next(), if !connections.is_empty() => (),
            };
        }
    });
    (address, online, forwarder)
}
