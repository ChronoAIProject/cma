use super::*;
use std::time::{Duration, Instant};

async fn get_file(client: reqwest::Client, url: String, cap: u64) -> (StatusCode, u128) {
    let start = Instant::now();
    let response = client
        .get(url)
        .query(&[("path", FILE_PATH), ("max_bytes", &cap.to_string())])
        .send()
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.bytes().await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    if status == StatusCode::OK {
        use base64::Engine as _;
        assert_eq!(body["path"], FILE_PATH);
        let actual = base64::engine::general_purpose::STANDARD
            .decode(body["content_base64"].as_str().unwrap())
            .unwrap();
        assert_eq!(body["size_bytes"], actual.len());
        if cap == runtime::WEB_PREVIEW_BYTES {
            assert_eq!(actual.len(), 1_048_576);
            assert!(actual.iter().all(|&byte| byte == 0xa5));
            assert_eq!(body["sha256"], runtime::WEB_PREVIEW.sha256);
        } else {
            assert_eq!(body["sha256"], runtime::digest());
            assert_eq!(actual, FILE_BYTES);
        }
    } else {
        println!("file_preview status={status} code={}", body["code"]);
    }
    (status, start.elapsed().as_millis())
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI disposable replica set"]
fn relayed_previews_survive_two_held_bulk_reads_and_a_hundred_simultaneous_readers() {
    // Both HTTP servers poll the full authorization chain on AM-sized workers.
    crate::startup::runtime().block_on(run_previews());
}

async fn run_previews() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_preview_{}", uuid::Uuid::new_v4().simple());
    let db = admin.database(&name);
    let agent = resources(&admin, &name).await;
    let replicas = [
        Replica::bind(&uri, &db, &agent, 0, None).await,
        Replica::bind(&uri, &db, &agent, 1, None).await,
    ];
    let selected =
        super::super::preferred_member(replicas[0].instance.coordinator.store.as_ref(), &agent.id)
            .await;
    let index = replicas
        .iter()
        .position(|replica| replica.instance.coordinator.instance_id == selected)
        .unwrap();
    let (owner, peer) = (&replicas[index], &replicas[1 - index]);
    let _authority = owner
        .instance
        .coordinator
        .acquire(&agent.id)
        .await
        .unwrap()
        .unwrap();
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    *owner.runtime.held_bulk.lock().unwrap() = Some(gate.clone());
    let url = format!(
        "{}/api/v1/agents/{}/files/content",
        peer.instance.address, agent.id
    );
    // Bulk requests deliberately span all three preview waves. Bound arrival
    // and completion separately so their own hold time cannot cancel them.
    let bulk_http = reqwest::Client::builder().no_proxy().build().unwrap();
    let first = tokio::spawn(get_file(bulk_http.clone(), url.clone(), 32 * 1024 * 1024));
    let second = tokio::spawn(get_file(bulk_http, url.clone(), 32 * 1024 * 1024));
    tokio::time::timeout(Duration::from_secs(2), async {
        while owner.runtime.reads.load(SeqCst) != 2 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();
    let http = client();
    let mut total = 0;
    for (count, cap) in [
        (2usize, 1024),
        (100, 1024),
        (100, runtime::WEB_PREVIEW_BYTES),
    ] {
        let start = Instant::now();
        let requests = futures_util::future::join_all(
            (0..count).map(|_| get_file(http.clone(), url.clone(), cap)),
        );
        let results = tokio::select! {
            results = requests => results,
            _ = async {
                loop {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    for replica in &replicas {
                        assert!(replica.instance.coordinator.maintain().await.unwrap().is_empty());
                    }
                }
            } => unreachable!(),
        };
        let mut elapsed: Vec<_> = results.iter().map(|(_, ms)| *ms).collect();
        elapsed.sort_unstable();
        let ok = results
            .iter()
            .filter(|(status, _)| *status == StatusCode::OK)
            .count();
        total += ok;
        println!(
            "file_preview wave={count} cap={cap} ok={ok} p50_ms={} p95_ms={} max_ms={} wall_ms={}",
            elapsed[(count - 1) / 2],
            elapsed[(count * 95).div_ceil(100) - 1],
            elapsed[count - 1],
            start.elapsed().as_millis()
        );
    }
    gate.add_permits(2);
    let bulk = tokio::time::timeout(Duration::from_secs(5), async {
        [first.await.unwrap(), second.await.unwrap()]
    })
    .await
    .expect("both held reads must complete promptly after release");
    db.drop().await.unwrap();
    assert_eq!(total, 202);
    assert_eq!(owner.runtime.reads.load(SeqCst), 204);
    assert_eq!(peer.runtime.reads.load(SeqCst), 0);
    assert!(bulk.iter().all(|(status, _)| *status == StatusCode::OK));
}
