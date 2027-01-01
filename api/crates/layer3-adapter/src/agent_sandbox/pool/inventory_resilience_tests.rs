use super::{
    fixture::{prefix, Fixture},
    tests::spec,
    *,
};
use serde_json::json;

fn mark_ready(fixture: &Fixture, binding: &NativePoolBinding, count: u32) {
    fixture.edit("sandboxwarmpools", &binding.name, |row| {
        row["status"] = json!({
            "observedGeneration": row["metadata"]["generation"],
            "readyReplicas": count,
        });
    });
}

#[tokio::test]
async fn inventory_returns_healthy_pools_when_another_pool_is_terminating_missing_template_or_drifted(
) {
    for fault in ["terminating", "missing_template", "drifted", "corrupt"] {
        let fixture = Fixture::new().await;
        let broken = fixture.client.configure(&spec(), 1).await.unwrap().binding;
        let mut other = spec();
        other.cpu_millis += 250;
        let healthy = fixture.client.configure(&other, 2).await.unwrap().binding;
        mark_ready(&fixture, &healthy, 2);

        match fault {
            "terminating" => {
                fixture.edit("sandboxwarmpools", &broken.name, |row| {
                    row["metadata"]["deletionTimestamp"] = json!("2026-11-28T00:00:00Z");
                });
            }
            "missing_template" => {
                fixture.state.lock().unwrap().rows.remove(&format!(
                    "{}/sandboxtemplates/{}",
                    prefix(),
                    broken.template_name
                ));
            }
            "drifted" => {
                fixture.edit("sandboxtemplates", &broken.template_name, |row| {
                    row["spec"]["podTemplate"]["spec"]["containers"][0]["image"] =
                        json!("drifted:tag");
                });
            }
            _ => {
                fixture.edit("sandboxwarmpools", &broken.name, |row| {
                    row["metadata"]["annotations"][DEFINITION_ANNOTATION] = json!("{invalid");
                });
            }
        }

        let before = fixture.state.lock().unwrap().calls.len();
        let listed = fixture.client.inventory().await.unwrap();
        let broken_read = format!("GET {}/sandboxtemplates/{}", prefix(), broken.template_name);
        let healthy_read = format!(
            "GET {}/sandboxtemplates/{}",
            prefix(),
            healthy.template_name
        );
        {
            let state = fixture.state.lock().unwrap();
            let calls = &state.calls[before..];
            assert_eq!(
                calls
                    .iter()
                    .filter(|(call, _)| *call == broken_read)
                    .count(),
                usize::from(matches!(fault, "missing_template" | "drifted")),
                "{fault}"
            );
            assert_eq!(
                calls
                    .iter()
                    .filter(|(call, _)| *call == healthy_read)
                    .count(),
                1,
                "{fault}"
            );
        }
        assert_eq!(listed.len(), 1, "{fault}");
        assert_eq!(listed[0].binding, healthy, "{fault}");
        assert_eq!(listed[0].ready_replicas, 2, "{fault}");
        assert!(listed[0].observed, "{fault}");
        assert_eq!(
            fixture.client.select(&other).await.unwrap(),
            Some(healthy),
            "{fault}"
        );
    }
}

#[tokio::test]
async fn inventory_still_fails_closed_on_template_api_server_errors() {
    let fixture = Fixture::new().await;
    let pool = fixture.client.configure(&spec(), 1).await.unwrap().binding;
    fixture.state.lock().unwrap().read_replies.push_back((
        format!("{}/sandboxtemplates/{}", prefix(), pool.template_name),
        500,
        json!({
            "apiVersion": "v1",
            "kind": "Status",
            "status": "Failure",
            "reason": "InternalError",
            "message": "api server unavailable",
            "code": 500,
        }),
    ));
    assert!(matches!(
        fixture.client.inventory().await,
        Err(crate::AdapterError::Unavailable(_))
    ));
}

#[tokio::test]
async fn inventory_discovers_pool_templates_concurrently_within_bound() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let fixture = Fixture::new().await;
    let pool_count = management::INVENTORY_DISCOVERY_CONCURRENCY + 8;
    let mut expected_names = Vec::with_capacity(pool_count);
    for index in 0..pool_count {
        let mut s = spec();
        s.cpu_millis += (index as u32) * 100;
        let binding = fixture.client.configure(&s, 1).await.unwrap().binding;
        expected_names.push(binding.name);
    }
    expected_names.sort();

    let rows = Arc::new(fixture.state.lock().unwrap().rows.clone());
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let barrier = Arc::new(tokio::sync::Barrier::new(2));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = {
        let rows = rows.clone();
        let in_flight = in_flight.clone();
        let max_in_flight = max_in_flight.clone();
        let started = started.clone();
        let barrier = barrier.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let rows = rows.clone();
                let in_flight = in_flight.clone();
                let max_in_flight = max_in_flight.clone();
                let started = started.clone();
                let barrier = barrier.clone();
                tokio::spawn(async move {
                    let mut input = Vec::new();
                    let mut buf = [0_u8; 4096];
                    loop {
                        let Ok(n) = socket.read(&mut buf).await else {
                            return;
                        };
                        if n == 0 {
                            return;
                        }
                        input.extend_from_slice(&buf[..n]);
                        if input.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    let head = String::from_utf8_lossy(&input);
                    let path = head
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/")
                        .split('?')
                        .next()
                        .unwrap_or("/");
                    let body = if path == format!("{}/sandboxwarmpools", prefix()) {
                        let items: Vec<_> = rows
                            .iter()
                            .filter(|(k, _)| k.starts_with(&format!("{path}/")))
                            .map(|(_, v)| v.clone())
                            .collect();
                        json!({
                            "apiVersion": API_VERSION,
                            "kind": "SandboxWarmPoolList",
                            "metadata": {"resourceVersion": "1"},
                            "items": items,
                        })
                    } else if path.starts_with(&format!("{}/sandboxtemplates/", prefix())) {
                        let active = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                        max_in_flight.fetch_max(active, Ordering::SeqCst);
                        if started.fetch_add(1, Ordering::SeqCst) < 2 {
                            barrier.wait().await;
                        } else {
                            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                        }
                        in_flight.fetch_sub(1, Ordering::SeqCst);
                        rows.get(path).cloned().unwrap_or_else(|| json!({}))
                    } else {
                        json!({})
                    };
                    let bytes = serde_json::to_vec(&body).unwrap();
                    let response = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                        bytes.len()
                    );
                    let _ = socket.write_all(response.as_bytes()).await;
                    let _ = socket.write_all(&bytes).await;
                });
            }
        })
    };

    let kubernetes = kube::Client::try_from(kube::Config::new(
        format!("http://{address}").parse().unwrap(),
    ))
    .unwrap();
    let client = AgentSandboxPools::new(kubernetes, super::super::tests::config());
    let listed = tokio::time::timeout(std::time::Duration::from_secs(5), client.inventory())
        .await
        .expect("concurrent template discovery must not serialize on the barrier")
        .unwrap();
    server.abort();

    let actual_names: Vec<_> = listed.into_iter().map(|s| s.binding.name).collect();
    assert_eq!(actual_names, expected_names);
    let peak = max_in_flight.load(Ordering::SeqCst);
    assert!(peak >= 2, "expected concurrent template GETs, peak={peak}");
    assert!(
        peak <= management::INVENTORY_DISCOVERY_CONCURRENCY,
        "peak concurrency {peak} exceeded bound {}",
        management::INVENTORY_DISCOVERY_CONCURRENCY,
    );
}
