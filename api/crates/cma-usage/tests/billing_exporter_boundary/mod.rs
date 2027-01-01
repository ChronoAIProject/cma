use cma_types::{SandboxId, SubjectId};
use cma_usage::{
    billing_exporter::{BillingExporter, BillingProviderConfig, BillingStore, Delivery},
    billing_provider_gate::*,
    sandbox_usage::{Allocation, UsageEvent, UsageEventKind},
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

#[test]
fn billing_provider_inputs_preserve_identity_order_and_limits() {
    let observed = Subscription {
        id: Some("id"),
        owner: Some("owner"),
        plan: Some("plan"),
        status: Some("active"),
        timing: Some("calendar"),
    };
    assert!(billing_subscription(&observed, "id", "owner", "plan"));
    assert!(!billing_subscription(&observed, "id", "another", "plan"));
    assert!(billing_customer(Some("owner"), Some("Etc/UTC"), "owner"));
    assert!(!billing_customer(None, Some("UTC"), "owner"));
    assert!(billing_metric_definition(
        Some("metric"),
        Some("sum_agg"),
        Some("quantity"),
        "metric"
    ));
    assert!(!billing_metric_definition(
        Some("metric"),
        Some("sum_agg"),
        None,
        "metric"
    ));
    let charges = [
        PlanCharge {
            nested_code: Some("metric"),
            direct_code: None,
            model: Some("graduated"),
        },
        PlanCharge {
            nested_code: None,
            direct_code: Some("metric"),
            model: Some("standard"),
        },
    ];
    assert!(billing_standard_charge(&charges, "metric"));
    assert!(!billing_standard_charge(&charges[..1], "metric"));
    assert!(matches!(
        billing_batch_plan(1, "url", "url", "owner", "owner", 0),
        BatchPlan::NoEvents
    ));
    assert!(matches!(
        billing_batch_plan(1, "url", "url", "wrong", "owner", 0),
        BatchPlan::OwnerMismatch
    ));
    assert!(matches!(billing_post_reply(201), PostReply::Acknowledged));
    assert!(matches!(billing_post_reply(500), PostReply::OutcomeUnknown));
    assert!(matches!(billing_post_reply(600), PostReply::Rejected));
    assert!(billing_reply_bytes(1048575, 1));
    assert!(!billing_reply_bytes(1048575, 2));
    assert!(matches!(
        billing_claim::<u64, &str>(Err("fixture")),
        BillingClaim::ReportError("fixture")
    ));
    assert!(matches!(
        billing_frozen_batch::<u64, &str>(Some(Err("fixture"))),
        FrozenBillingPlan::Invalid
    ));
    assert_eq!(
        billing_worker_schedule(false, true, false),
        [
            None,
            Some(UsageWorker::Meter),
            Some(UsageWorker::RawExport),
            None
        ],
    );
}

#[derive(Default)]
struct Store {
    steps: Mutex<Vec<&'static str>>,
    frozen: Mutex<Option<Value>>,
}

#[async_trait::async_trait]
impl BillingStore for Store {
    type Error = &'static str;

    async fn claim_usage_delivery(&self, _: i64) -> Result<Option<Delivery>, Self::Error> {
        let mut steps = self.steps.lock().unwrap();
        if steps.is_empty() {
            steps.push("claim");
            let allocation = Allocation {
                running: true,
                cpu_millis: 1500,
                memory_mib: 2048,
                disk_gib: 10,
            };
            return Ok(Some(Delivery {
                event: UsageEvent {
                    sandbox_id: SandboxId("sandbox-fixture".into()),
                    owner: SubjectId("owner-fixture".into()),
                    revision: 2,
                    source_seq: 4,
                    kind: UsageEventKind::Checkpoint,
                    started_at: 86_390,
                    ended_at: 86_410,
                    quantity: allocation.usage(20).unwrap(),
                    next_allocation: allocation.clone(),
                    allocation,
                    status: "active".into(),
                },
                claim: "claim-fixture".into(),
                payload: None,
            }));
        }
        steps.push("end");
        Ok(None)
    }

    async fn freeze_usage_delivery(
        &self,
        delivery: &Delivery,
        batch: &Value,
        _: i64,
    ) -> Result<(), Self::Error> {
        assert_eq!(delivery.claim, "claim-fixture");
        self.steps.lock().unwrap().push("freeze");
        *self.frozen.lock().unwrap() = Some(batch.clone());
        Ok(())
    }

    async fn renew_usage_delivery(&self, delivery: &Delivery, _: i64) -> Result<(), Self::Error> {
        assert_eq!(delivery.claim, "claim-fixture");
        self.steps.lock().unwrap().push("renew");
        Ok(())
    }

    async fn begin_usage_delivery(&self, delivery: &Delivery, _: i64) -> Result<(), Self::Error> {
        assert_eq!(delivery.claim, "claim-fixture");
        self.steps.lock().unwrap().push("begin");
        Ok(())
    }

    async fn finish_usage_delivery(
        &self,
        delivery: &Delivery,
        _: i64,
        error: Option<&'static str>,
    ) -> Result<(), Self::Error> {
        assert_eq!(delivery.claim, "claim-fixture");
        assert_eq!(error, None);
        self.steps.lock().unwrap().push("finish");
        Ok(())
    }
}

async fn exchange(socket: &mut TcpStream, reply: Value) -> (String, Vec<u8>) {
    let mut bytes = Vec::new();
    let end = loop {
        assert_ne!(socket.read_buf(&mut bytes).await.unwrap(), 0);
        if let Some(position) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
    };
    let headers = std::str::from_utf8(&bytes[..end]).unwrap();
    let line = headers.lines().next().unwrap().to_owned();
    let length = headers
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap_or(0);
    while bytes.len() < end + length {
        assert_ne!(socket.read_buf(&mut bytes).await.unwrap(), 0);
    }
    let reply = reply.to_string();
    socket
        .write_all(
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    (line, bytes[end..end + length].to_vec())
}

#[tokio::test]
async fn billing_exporter_freezes_and_verifies_before_beginning_the_post() {
    let store = Arc::new(Store::default());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api_url = format!("http://{}/api/v1/", listener.local_addr().unwrap())
        .parse()
        .unwrap();
    let server_store = store.clone();
    let provider = tokio::spawn(async move {
        let mut routes = vec![
            (
                "GET /api/v1/subscriptions/owner-fixture:starter HTTP/1.1".to_string(),
                json!({
                    "subscription": {
                        "external_id":"owner-fixture:starter", "external_customer_id":"owner-fixture",
                        "plan_code":"starter", "status":"active", "billing_time":"calendar", "plan":{
                            "charges": cma_usage::billing_payload::METRICS.map(|code| json!({
                                "billable_metric_code": code, "charge_model": "standard",
                            })),
                        },
                    },
                }),
            ),
            (
                "GET /api/v1/customers/owner-fixture HTTP/1.1".to_string(),
                json!({
                    "customer": { "external_id": "owner-fixture", "timezone": "Etc/UTC" },
                }),
            ),
        ];
        for code in cma_usage::billing_payload::METRICS {
            routes.push((format!("GET /api/v1/billable_metrics/{code} HTTP/1.1"), json!({
                "billable_metric": { "code": code, "aggregation_type": "sum_agg", "field_name": "quantity" },
            })));
        }
        for (expected, reply) in routes {
            let (mut socket, _) = listener.accept().await.unwrap();
            assert_eq!(
                *server_store.steps.lock().unwrap(),
                ["claim", "renew", "freeze"]
            );
            let (line, body) = exchange(&mut socket, reply).await;
            assert_eq!(line, expected);
            assert!(body.is_empty());
        }
        let (mut socket, _) = listener.accept().await.unwrap();
        assert_eq!(
            *server_store.steps.lock().unwrap(),
            ["claim", "renew", "freeze", "begin"]
        );
        let (line, body) = exchange(&mut socket, json!({})).await;
        assert_eq!(line, "POST /api/v1/events/batch HTTP/1.1");
        let actual: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            actual["events"],
            server_store.frozen.lock().unwrap().as_ref().unwrap()["events"]
        );
    });
    let worker = BillingExporter::new(
        store.clone(),
        BillingProviderConfig {
            api_url,
            api_key: "fixture-only".to_string().into(),
            plan_code: "starter".into(),
        },
    )
    .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        tokio::join!(worker.sweep(), async { provider.await.unwrap() });
    })
    .await
    .unwrap();
    assert_eq!(
        *store.steps.lock().unwrap(),
        ["claim", "renew", "freeze", "begin", "finish", "end"]
    );
}
