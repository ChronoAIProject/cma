use axum::http::{Method, StatusCode};
use cma_gateway::{
    activity::{
        policy::RequestAuditPolicy,
        queue::{ActivityQueue, ActivitySink},
    },
    channel_storage_retention::{exclude_markers, has_marker, root_allocation_filter},
    delegation::{validate, validate_owner},
    gateway::{channel_deletion, connections},
    response_text,
};
use layer2_core::{
    bots::BotError, resource_access::ResourceOwner, ActivityAction, ActivityId, ActivityOutcome,
    ActivityQuery, ActivityRecord, ActivityStore, ActivityTarget, DetailKey, Page, StoreError,
    SubjectId,
};
use mongodb::bson::doc;
use serde_json::json;
use std::sync::{Arc, Mutex};

mod binding_diagnostics;
mod binding_documents;
mod bot_setup;
mod bot_worker;
mod channel_usage_records;
mod cleanup;
mod connection_inventory;
mod legacy_finalization;
mod observed_binding;
mod request_activity;

#[derive(Default)]
struct RecordingStore(Mutex<Vec<ActivityRecord>>);

#[async_trait::async_trait]
impl ActivityStore for RecordingStore {
    async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
        panic!("the queue must persist batches")
    }

    async fn append_many(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
        self.0.lock().unwrap().extend_from_slice(records);
        Ok(())
    }

    async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
        Ok(Page::new(self.0.lock().unwrap().clone(), None))
    }
}

#[tokio::test]
async fn activity_queue_refuses_over_budget_and_drains_in_admission_order() {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let metrics = recorder.handle();
    let _recording = metrics::set_default_local_recorder(&recorder);
    let store = Arc::new(RecordingStore::default());
    let (queue, worker) = ActivityQueue::new(store.clone());
    let oversized = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded)
        .on(ActivityTarget::Resource("a".repeat(16_777_216)));
    assert!(!queue.try_enqueue(oversized));
    let mut last = None;
    for index in 0..10_000 {
        let mut row = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
        row.id = ActivityId(format!("act_fixture_{index}"));
        last = Some(row.clone());
        assert!(queue.try_enqueue(row));
    }
    for _ in 0..2 {
        assert!(!queue.try_enqueue(last.clone().unwrap()));
    }
    let (stop, signal) = tokio::sync::watch::channel(false);
    let worker = worker.spawn(signal);
    stop.send(true).unwrap();
    worker.await.unwrap();
    let rows = store.0.lock().unwrap();
    assert_eq!(rows.len(), 10_000);
    assert_eq!(rows.first().unwrap().id.0, "act_fixture_0");
    assert_eq!(rows.last(), last.as_ref());
    for _ in 0..3 {
        assert!(!queue.try_enqueue(last.clone().unwrap()));
    }
    let rendered = metrics.render();
    let expected = [
        "cma_activity_dropped_total{reason=\"byte_budget\"} 1",
        "cma_activity_dropped_total{reason=\"queue_full\"} 2",
        "cma_activity_dropped_total{reason=\"shutdown\"} 3",
    ];
    let mut counts: Vec<_> = rendered
        .lines()
        .filter(|line| line.starts_with("cma_activity_dropped_total{"))
        .collect();
    counts.sort_unstable();
    assert_eq!(counts, expected);
}

#[test]
fn operational_read_sampling_uses_exact_routes_status_and_uuid_residue() {
    let policy = RequestAuditPolicy::new(true);
    let mut row = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded)
        .by(SubjectId::new("fixture"));
    row.id = ActivityId("act_0000000000000000000000000000000f".into());
    let route = Some("/api/v1/sandboxes/{id}");
    assert!(!policy.retain(&Method::GET, route, StatusCode::OK, &row));
    assert!(policy.retain(&Method::GET, route, StatusCode::CREATED, &row));
    assert!(policy.retain(
        &Method::GET,
        Some("/api/v1/sandboxes/sbx_fixture"),
        StatusCode::OK,
        &row,
    ));
    row.id = ActivityId("act_00000000000000000000000000000010".into());
    assert!(policy.retain(&Method::HEAD, route, StatusCode::OK, &row));
    row.id = ActivityId("act_bad".into());
    assert!(policy.retain(&Method::HEAD, route, StatusCode::OK, &row));
}

#[test]
fn delegated_mutation_requires_graphic_key_and_exact_local_route() {
    let path = "/api/v1/workspaces/wks_fixture/agents?expand=1";
    let refused = Err(BotError::Invalid(
        "This operation is not available through delegated CMA access; mutations require an idempotency key.".into(),
    ));
    assert_eq!(
        validate(&Method::POST, path, Some(&"a".repeat(256))),
        Ok(())
    );
    assert_eq!(
        validate(&Method::POST, path, Some(&"a".repeat(257))),
        refused
    );
    assert_eq!(validate(&Method::POST, path, Some("a b")), refused);
    assert_eq!(validate(&Method::POST, path, Some("")), refused);
    for key in ["\t", "\u{1f}", "\u{7f}", "é"] {
        assert_eq!(validate(&Method::POST, path, Some(key)), refused);
    }
    assert_eq!(validate(&Method::POST, path, Some("!~")), Ok(()));
    let prefix = "/api/v1/agents/agt_fixture?q=";
    let full = format!("{prefix}{}", "a".repeat(4096 - prefix.len()));
    assert_eq!(validate(&Method::GET, &full, None), Ok(()));
    assert_eq!(validate(&Method::GET, &(full + "a"), None), refused);
    for target in [
        "/api/v1/agents/agt_fixture/",
        "/api/v1//agents/agt_fixture",
        "/api/v1/agents/agt_fixture?q=\u{85}",
        "/api/v1/agents/agt_fixture?q=bad#tail",
        "/api/v1/agents/agt_fixture?q=bad\\tail",
    ] {
        assert_eq!(validate(&Method::GET, target, None), refused, "{target:?}");
    }
    for method in [
        Method::PATCH,
        Method::HEAD,
        Method::from_bytes(b"FIXTURE").unwrap(),
    ] {
        assert_eq!(validate(&method, path, Some("fixture")), refused);
    }
    assert_eq!(
        validate(
            &Method::GET,
            "/api/v1/agents/agt_fixture?q=é?next=/",
            Some(" ")
        ),
        Ok(())
    );
    assert_eq!(validate(&Method::POST, path, None), refused);
    assert_eq!(validate(&Method::GET, path, None), refused);
    assert_eq!(
        validate(&Method::GET, "/api/v1/agents/agt_fixture?field=a", None),
        Ok(())
    );
    assert_eq!(
        validate(&Method::GET, "/api/v1/agents/%61gt_fixture", None),
        refused
    );
}

#[test]
fn delegated_organization_creation_refuses_only_personal_creation_paths() {
    let subject = SubjectId::new("fixture");
    let organization = ResourceOwner::Organization {
        subject: subject.clone(),
    };
    let person = ResourceOwner::Person { subject };
    let route = "/api/v1/marketplace/agent-profiles/public/fork?copy=1";
    assert_eq!(
        validate_owner(&Method::POST, route, &organization),
        Err(BotError::Invalid("This creation operation supports personal ownership only. Organization Bot creation requires the Bot setup action.".into()))
    );
    assert_eq!(validate_owner(&Method::POST, route, &person), Ok(()));
    assert_eq!(
        validate_owner(&Method::POST, "/api/v1/sandboxes?route=/api/v2/responses?extra", &organization),
        Err(BotError::Invalid("This creation operation supports personal ownership only. Organization Bot creation requires the Bot setup action.".into()))
    );
    assert_eq!(validate_owner(&Method::GET, route, &organization), Ok(()));
    assert_eq!(
        validate_owner(&Method::POST, "/api/v2/responses", &organization),
        Ok(())
    );
}

#[test]
fn continuation_uses_only_exact_public_tags_in_fragment_order() {
    let response = json!({"output":[
        {"type":"Message","content":[{"type":"output_text","text":"skip case"}]},
        {"type":"message","content":[
            {"type":"output_text ","text":"skip suffix"},
            {"type":"output_text","text":7},
            {"type":"output_text","text":"first"}
        ]},
        {"type":"reasoning","content":[{"type":"output_text","text":"skip reasoning"}]},
        {"type":"message","content":[{"type":"output_text","text":"second"}]}
    ]});
    assert_eq!(response_text(&response), "first\n\nsecond");
    assert_eq!(
        response_text(&json!({"output":[{"type":"message","content":[{"type":"output_text","text":""}]}]})),
        "You are signed in. I couldn't finish the follow-up request; please send another message to continue."
    );
}

#[test]
fn continuation_caps_joined_text_at_a_utf8_boundary() {
    let prefix = "a".repeat(32_767);
    let response = |text: String| {
        json!({"output":[
            {"type":"message","content":[{"type":"output_text","text":text}]}
        ]})
    };
    assert_eq!(response_text(&response(format!("{prefix}é"))), prefix);
    let exact = format!("{prefix}z");
    assert_eq!(response_text(&response(format!("{exact}é"))), exact);
}

#[test]
fn public_gateway_identifiers_keep_distinct_wire_rules() {
    assert!(channel_deletion::valid_channel("channel/fixture", 1));
    assert!(!channel_deletion::valid_channel("channel/fixture", 0));
    assert!(channel_deletion::valid_channel(&"a".repeat(512), 1));
    assert!(!channel_deletion::valid_channel(&"a".repeat(513), 1));
    assert!(!channel_deletion::valid_channel(" channel", 1));
    assert_eq!(connections::reference(" channel"), Ok(()));
    assert_eq!(connections::reference(&"x".repeat(4096)), Ok(()));
    assert_eq!(
        connections::reference(&"x".repeat(4097)),
        Err(BotError::Unavailable)
    );
    assert_eq!(connections::reference(".."), Err(BotError::Unavailable));
    assert_eq!(connections::reference("."), Err(BotError::Unavailable));
    assert_eq!(connections::reference(""), Err(BotError::Unavailable));
    assert_eq!(connections::reference("\u{a0}id\u{3000}"), Ok(()));
    assert_eq!(connections::reference(&"é".repeat(2048)), Ok(()));
    assert_eq!(
        connections::reference(&"é".repeat(2049)),
        Err(BotError::Unavailable)
    );
    assert_eq!(
        connections::reference("a\u{85}"),
        Err(BotError::Unavailable)
    );
    for invalid in [".", "..", "", "\u{a0}id", "id\u{3000}", "id\u{9f}"] {
        assert!(!channel_deletion::valid_id(invalid, 8), "{invalid:?}");
    }
    assert!(channel_deletion::valid_id("éé", 4));
    assert!(!channel_deletion::valid_id("éé", 3));
    assert!(channel_deletion::valid_id("a\u{a0}b", 4));
    assert!(channel_deletion::valid_id("a\u{200b}", 4));
}

#[test]
fn channel_retention_uses_historical_bson_presence_and_exact_filter() {
    assert_eq!(
        root_allocation_filter(),
        doc! { "$or": [
            { "creates_sandbox": true },
            { "record.placement.kind": { "$nin": ["reuse_parent", "existing_agent"] } },
            { "sandbox_admission": { "$exists": true } },
        ] }
    );
    let mut filter = doc! {"_id": "sbx_fixture"};
    let fields = [
        "channel_creation",
        "channel_provisioning",
        "channel_home_provenance",
        "channel_home_prepare_evidence",
        "channel_retirement",
        "channel_storage_retention",
        "channel_history_seal",
        "channel_retirement_finalization",
    ];
    for field in fields {
        assert!(has_marker(&doc! {field: null}));
    }
    assert!(!has_marker(
        &doc! {"channel_history_seal_sha256": "fixture"}
    ));
    exclude_markers(&mut filter);
    assert_eq!(filter.len(), 9);
    assert_eq!(filter.get_str("_id").unwrap(), "sbx_fixture");
    for field in fields {
        assert_eq!(
            filter.get_document(field).unwrap(),
            &doc! {"$exists": false}
        );
    }
}

#[test]
fn continuation_status_distinguishes_delivery_poll_and_refusal() {
    use cma_gateway::{continuation_status, ContinuationStatus};
    for status in ["completed", "failed", "incomplete"] {
        assert_eq!(
            continuation_status(Some(status)),
            ContinuationStatus::Deliver
        );
    }
    for status in ["queued", "in_progress"] {
        assert_eq!(continuation_status(Some(status)), ContinuationStatus::Poll);
    }
    for status in [
        None,
        Some("Completed"),
        Some("cancelled"),
        Some("completed "),
    ] {
        assert_eq!(continuation_status(status), ContinuationStatus::Unavailable);
    }
}

#[tokio::test(start_paused = true)]
async fn activity_worker_retries_the_original_batch() {
    struct RetryStore(Mutex<Vec<Vec<ActivityRecord>>>);
    #[async_trait::async_trait]
    impl ActivityStore for RetryStore {
        async fn append(&self, _: &ActivityRecord) -> Result<(), StoreError> {
            panic!("the queue must persist batches")
        }

        async fn append_many(&self, records: &[ActivityRecord]) -> Result<(), StoreError> {
            let mut attempts = self.0.lock().unwrap();
            attempts.push(records.to_vec());
            if attempts.len() <= 2 {
                Err(StoreError::Unavailable("fixture".into()))
            } else {
                Ok(())
            }
        }

        async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            Ok(Page::new(vec![], None))
        }
    }

    let store = Arc::new(RetryStore(Mutex::new(vec![])));
    let (queue, worker) = ActivityQueue::new(store.clone());
    let row = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded);
    assert!(queue.try_enqueue(row.clone()));
    let (stop, signal) = tokio::sync::watch::channel(false);
    let worker = worker.spawn(signal);
    let wait = |ms| async move {
        tokio::time::advance(std::time::Duration::from_millis(ms)).await;
        tokio::task::yield_now().await;
    };
    tokio::task::yield_now().await;
    wait(250).await;
    assert_eq!(*store.0.lock().unwrap(), vec![vec![row.clone()]]);
    wait(99).await;
    assert_eq!(store.0.lock().unwrap().len(), 1);
    wait(1).await;
    assert_eq!(store.0.lock().unwrap().len(), 2);
    wait(199).await;
    assert_eq!(store.0.lock().unwrap().len(), 2);
    wait(1).await;
    assert_eq!(*store.0.lock().unwrap(), vec![vec![row]; 3]);
    stop.send(true).unwrap();
    worker.await.unwrap();
}

#[tokio::test]
async fn gateway_delete_preserves_protocol_and_status_precedence() {
    use axum::{extract::Path, routing::get, Router};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().route(
        "/{status}/{protocol}",
        get(|Path((status, protocol)): Path<(u16, String)>| async move {
            (
                StatusCode::from_u16(status).unwrap(),
                [("cmaeg-protocol-version", protocol)],
            )
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = reqwest::Client::new();
    for (status, protocol, result) in [
        (200, "1", Ok(())),
        (204, "1", Ok(())),
        (404, "1", Ok(())),
        (404, "2", Err(BotError::Unavailable)),
        (404, "01", Err(BotError::Unavailable)),
        (404, "11", Err(BotError::Unavailable)),
        (401, "2", Err(BotError::Forbidden)),
        (403, "1", Err(BotError::Forbidden)),
        (409, "2", Err(BotError::Conflict)),
        (202, "1", Err(BotError::Unavailable)),
    ] {
        let response = client
            .get(format!("{base}/{status}/{protocol}"))
            .send()
            .await
            .unwrap();
        assert_eq!(channel_deletion::interactive_delete(&response), result);
    }
    server.abort();
}

#[tokio::test]
async fn connection_requests_preserve_status_and_protocol_precedence() {
    use axum::{extract::State, response::IntoResponse, routing::get, Json, Router};
    use cma_gateway::gateway::connections::ChannelConnections;

    #[derive(Clone, Copy)]
    struct Reply {
        status: StatusCode,
        protocol: Option<&'static str>,
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let response = Arc::new(Mutex::new(Reply {
        status: StatusCode::OK,
        protocol: None,
    }));
    let app = Router::new()
        .route(
            "/v1/channel-connections/fixture",
            get(|State(response): State<Arc<Mutex<Reply>>>| async move {
                let Reply { status, protocol } = *response.lock().unwrap();
                let mut response = (
                    status,
                    Json(json!({"connection_ref":"fixture","status":"ready"})),
                )
                    .into_response();
                if let Some(protocol) = protocol {
                    response.headers_mut().insert(
                        "cmaeg-protocol-version",
                        axum::http::HeaderValue::from_static(protocol),
                    );
                }
                response
            }),
        )
        .with_state(response.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = ChannelConnections::new(reqwest::Client::new(), &base, &base).unwrap();
    let owner = ResourceOwner::Person {
        subject: SubjectId::new("fixture"),
    };
    for (status, protocol, expected) in [
        (StatusCode::UNAUTHORIZED, None, BotError::Forbidden),
        (StatusCode::FORBIDDEN, Some("2"), BotError::Forbidden),
        (StatusCode::NOT_FOUND, None, BotError::NotFound),
        (StatusCode::CONFLICT, Some("2"), BotError::Conflict),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Some("1"),
            BotError::Unavailable,
        ),
        (StatusCode::OK, None, BotError::Unavailable),
        (StatusCode::OK, Some("01"), BotError::Unavailable),
        (StatusCode::OK, Some("1,1"), BotError::Unavailable),
    ] {
        *response.lock().unwrap() = Reply { status, protocol };
        assert_eq!(
            client.get("fixture", &owner, "fixture").await.unwrap_err(),
            expected
        );
    }
    *response.lock().unwrap() = Reply {
        status: StatusCode::OK,
        protocol: Some("1"),
    };
    let observed = client.get("fixture", &owner, "fixture").await.unwrap();
    assert_eq!(observed.connection_ref, "fixture");
    assert_eq!(observed.status, "ready");
    server.abort();
}

#[tokio::test]
async fn audit_writer_requires_exact_writer_and_safe_route() {
    use cma_gateway::activity::audit_writer::ActivityAuditWriter;
    use cma_service_auth::request_audit::{Client, Credential, Event, Identity, Scope};
    use layer2_core::ActivityService;

    #[derive(Debug, PartialEq, Eq)]
    enum AuditCall {
        Read(ActivityId),
        Reserve(ActivityId),
        Bind(ActivityId),
        Finish(ActivityId),
    }

    #[derive(Default)]
    struct AuditStore(
        Mutex<Option<ActivityRecord>>,
        Mutex<Vec<(ActivityId, ActivityOutcome, u16)>>,
        Mutex<Vec<AuditCall>>,
    );
    #[async_trait::async_trait]
    impl ActivityStore for AuditStore {
        async fn append(&self, row: &ActivityRecord) -> Result<(), StoreError> {
            self.2
                .lock()
                .unwrap()
                .push(AuditCall::Reserve(row.id.clone()));
            *self.0.lock().unwrap() = Some(row.clone());
            Ok(())
        }
        async fn list(&self, _: &ActivityQuery) -> Result<Page<ActivityRecord>, StoreError> {
            Ok(Page::new(vec![], None))
        }
        async fn attempt(&self, id: &ActivityId) -> Result<Option<ActivityRecord>, StoreError> {
            self.2.lock().unwrap().push(AuditCall::Read(id.clone()));
            Ok(self
                .0
                .lock()
                .unwrap()
                .as_ref()
                .filter(|row| row.id == *id)
                .cloned())
        }
        async fn identify_attempt(&self, row: &ActivityRecord) -> Result<(), StoreError> {
            self.2.lock().unwrap().push(AuditCall::Bind(row.id.clone()));
            *self.0.lock().unwrap() = Some(row.clone());
            Ok(())
        }
        async fn finish_attempt(
            &self,
            id: &ActivityId,
            outcome: &ActivityOutcome,
            status: u16,
        ) -> Result<(), StoreError> {
            self.2.lock().unwrap().push(AuditCall::Finish(id.clone()));
            self.1
                .lock()
                .unwrap()
                .push((id.clone(), outcome.clone(), status));
            Ok(())
        }
    }

    let store = Arc::new(AuditStore::default());
    let principal = SubjectId::new("fixture");
    let writer = ActivityAuditWriter::new(
        principal.clone(),
        ActivityService::new(store.clone()),
        |_, _| ActivityAction::GatewayRecordWrite,
        |_| ActivityOutcome::Succeeded,
        |id| (id == "00000000-0000-4000-8000-000000000001").then_some(id),
    );
    let id = || "00000000-0000-4000-8000-000000000001".to_owned();
    let activity_id = || ActivityId("act_eg_00000000-0000-4000-8000-000000000001".into());
    let calls = || std::mem::take(&mut *store.2.lock().unwrap());
    let reserve = |route: &str| Event::Reserve {
        request_id: id(),
        method: "POST".into(),
        route: route.into(),
    };
    let finish = |status| Event::Finish {
        request_id: id(),
        status,
    };
    let long_path = format!("/{}", "a".repeat(256));
    assert_eq!(
        writer.write(None, reserve("/v1")).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        writer
            .write(Some(&SubjectId::new("other")), reserve("/v1"))
            .await,
        StatusCode::FORBIDDEN
    );
    let malformed_id = Event::Reserve {
        request_id: "invalid".into(),
        method: "POST".into(),
        route: "/v1".into(),
    };
    assert_eq!(
        writer.write(Some(&principal), malformed_id).await,
        StatusCode::BAD_REQUEST
    );
    assert!(calls().is_empty());
    for bad in [
        "",
        "Unknown",
        "unknown ",
        "unknown/",
        "/v1?query=bad",
        "/v1/%20",
        long_path.as_str(),
    ] {
        assert_eq!(
            writer.write(Some(&principal), reserve(bad)).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    }
    assert!(store.0.lock().unwrap().is_none());
    let exact_path = format!("/{}", "a".repeat(255));
    assert_eq!(
        writer.write(Some(&principal), reserve(&exact_path)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        calls(),
        [
            AuditCall::Read(activity_id()),
            AuditCall::Reserve(activity_id())
        ]
    );
    assert_eq!(
        writer.write(Some(&principal), reserve(&exact_path)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    assert_eq!(
        writer.write(Some(&principal), reserve("/v1")).await,
        StatusCode::CONFLICT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    for (method, status) in [
        ("GET", StatusCode::CONFLICT),
        ("TRACE", StatusCode::BAD_REQUEST),
    ] {
        let event = Event::Reserve {
            request_id: id(),
            method: method.into(),
            route: exact_path.clone(),
        };
        assert_eq!(writer.write(Some(&principal), event).await, status);
        assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    }
    let other_writer = ActivityAuditWriter::new(
        SubjectId::new("other"),
        ActivityService::new(store.clone()),
        |_, _| ActivityAction::GatewayRecordWrite,
        |_| ActivityOutcome::Succeeded,
        |request_id| Some(request_id),
    );
    assert_eq!(
        other_writer
            .write(Some(&SubjectId::new("other")), reserve(&exact_path))
            .await,
        StatusCode::CONFLICT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    assert_eq!(
        store
            .0
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .detail
            .get(DetailKey::RequestRoute),
        Some(exact_path.as_str())
    );
    let bind = |identity| Event::Bind {
        request_id: id(),
        identity,
    };
    assert_eq!(
        other_writer
            .write(Some(&SubjectId::new("other")), finish(100))
            .await,
        StatusCode::CONFLICT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    let identity = Identity {
        subject: "member".into(),
        scope: Scope::Organization,
        organization: Some("team".into()),
        credential: Credential::Bearer,
        client: Client::Api,
    };
    for invalid in [
        Identity {
            organization: None,
            ..identity.clone()
        },
        Identity {
            scope: Scope::Personal,
            ..identity.clone()
        },
        Identity {
            organization: Some(" padded".into()),
            ..identity.clone()
        },
        Identity {
            client: Client::Web,
            ..identity.clone()
        },
        Identity {
            credential: Credential::WebSession,
            ..identity.clone()
        },
        Identity {
            subject: "member\t".into(),
            ..identity.clone()
        },
    ] {
        assert_eq!(
            writer.write(Some(&principal), bind(invalid)).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    }
    assert!(store.0.lock().unwrap().as_ref().unwrap().actor.is_none());
    let set_outcome = |outcome| {
        std::mem::replace(
            &mut store.0.lock().unwrap().as_mut().unwrap().outcome,
            outcome,
        )
    };
    let pending = set_outcome(ActivityOutcome::Succeeded);
    assert_eq!(
        writer.write(Some(&principal), bind(identity.clone())).await,
        StatusCode::CONFLICT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    set_outcome(pending.clone());
    assert_eq!(
        writer.write(Some(&principal), bind(identity.clone())).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        calls(),
        [
            AuditCall::Read(activity_id()),
            AuditCall::Bind(activity_id())
        ]
    );
    assert_eq!(
        writer.write(Some(&principal), bind(identity.clone())).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    set_outcome(ActivityOutcome::Succeeded);
    assert_eq!(
        writer.write(Some(&principal), bind(identity.clone())).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    set_outcome(pending);
    let exact = store.0.lock().unwrap().clone().unwrap();
    for (key, changed) in [
        (DetailKey::ScopeOwner, "other-team"),
        (DetailKey::ActivityChannel, "cli"),
        (DetailKey::ActorScope, "personal"),
        (DetailKey::CredentialKind, "agent_key"),
    ] {
        let mut observed = exact.clone();
        observed.detail.record(key, changed);
        *store.0.lock().unwrap() = Some(observed);
        assert_eq!(
            writer.write(Some(&principal), bind(identity.clone())).await,
            StatusCode::CONFLICT,
        );
        assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    }
    let mut observed = exact.clone();
    observed.actor = Some(SubjectId::new("other-member"));
    *store.0.lock().unwrap() = Some(observed);
    assert_eq!(
        writer.write(Some(&principal), bind(identity.clone())).await,
        StatusCode::CONFLICT,
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    *store.0.lock().unwrap() = Some(exact);
    assert_eq!(
        writer
            .write(
                Some(&principal),
                bind(Identity {
                    client: Client::Cli,
                    ..identity
                })
            )
            .await,
        StatusCode::CONFLICT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    {
        let rows = store.0.lock().unwrap();
        let row = rows.as_ref().unwrap();
        assert_eq!(row.actor.as_ref().map(SubjectId::as_str), Some("member"));
        assert_eq!(row.detail.get(DetailKey::ScopeOwner), Some("team"));
        assert_eq!(row.detail.get(DetailKey::ActivityChannel), Some("api"));
        assert_eq!(row.detail.get(DetailKey::ActorScope), Some("organization"));
        assert_eq!(row.detail.get(DetailKey::CredentialKind), Some("bearer"));
    }
    for bad in [100, 102, 199, 600] {
        assert_eq!(
            writer.write(Some(&principal), finish(bad)).await,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    }
    for allowed in [101, 200, 599] {
        assert_eq!(
            writer.write(Some(&principal), finish(allowed)).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            calls(),
            [
                AuditCall::Read(activity_id()),
                AuditCall::Finish(activity_id())
            ]
        );
    }
    {
        let mut stored = store.0.lock().unwrap();
        let row = stored.as_mut().unwrap();
        row.outcome = ActivityOutcome::Succeeded;
        row.detail.record(DetailKey::HttpStatus, "200");
    }
    assert_eq!(
        writer.write(Some(&principal), finish(200)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    assert_eq!(
        writer.write(Some(&principal), finish(599)).await,
        StatusCode::CONFLICT
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    *store.0.lock().unwrap() = None;
    assert_eq!(
        writer.write(Some(&principal), finish(100)).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(calls(), [AuditCall::Read(activity_id())]);
    assert_eq!(
        writer.write(Some(&principal), reserve("unknown")).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        calls(),
        [
            AuditCall::Read(activity_id()),
            AuditCall::Reserve(activity_id())
        ]
    );
    let owner_key = Identity {
        subject: "member".into(),
        scope: Scope::Personal,
        organization: None,
        credential: Credential::OwnerKey,
        client: Client::Sdk,
    };
    assert_eq!(
        writer.write(Some(&principal), bind(owner_key)).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        calls(),
        [
            AuditCall::Read(activity_id()),
            AuditCall::Bind(activity_id())
        ]
    );
    assert_eq!(
        *store.1.lock().unwrap(),
        [101, 200, 599].map(|status| (
            ActivityId("act_eg_00000000-0000-4000-8000-000000000001".into()),
            ActivityOutcome::Succeeded,
            status,
        ))
    );
    let guard = store.0.lock().unwrap();
    let row = guard.as_ref().unwrap();
    assert_eq!(row.detail.get(DetailKey::ActivityChannel), Some("sdk"));
    assert_eq!(row.detail.get(DetailKey::CredentialKind), Some("agent_key"));
    assert_eq!(row.detail.get(DetailKey::ActorScope), Some("personal"));
}

#[test]
fn delegated_routes_keep_version_and_method_boundaries() {
    let refused = Err(BotError::Invalid(
        "This operation is not available through delegated CMA access; mutations require an idempotency key.".into(),
    ));
    for (method, path, expected) in [
        (Method::POST, "/api/v1/sandboxes/sbx_fixture/pause", Ok(())),
        (
            Method::GET,
            "/api/v1/sandboxes/sbx_fixture/pause",
            refused.clone(),
        ),
        (
            Method::GET,
            "/api/v1/event-worker-profiles/evp_fixture/revisions",
            refused.clone(),
        ),
        (
            Method::POST,
            "/api/v1/event-worker-profiles/evp_fixture/revisions",
            refused.clone(),
        ),
        (
            Method::GET,
            "/api/v1/event-worker-profiles/evp_fixture/revisions/1",
            Ok(()),
        ),
        (
            Method::POST,
            "/api/v1/agent-profiles/agp_fixture/revisions",
            Ok(()),
        ),
        (
            Method::PUT,
            "/api/v1/event-worker-profiles/evp_fixture",
            Ok(()),
        ),
        (Method::DELETE, "/api/v1/agents/agt_fixture", Ok(())),
        (
            Method::DELETE,
            "/api/v2/agents/agt_fixture",
            refused.clone(),
        ),
        (
            Method::GET,
            "/api/v2/agents/agt_fixture/responses/res_fixture/controls",
            Ok(()),
        ),
        (
            Method::POST,
            "/api/v2/agents/agt_fixture/responses/res_fixture/controls",
            Ok(()),
        ),
        (
            Method::PUT,
            "/api/v2/agents/agt_fixture/responses/res_fixture/controls",
            refused,
        ),
    ] {
        assert_eq!(
            validate(&method, path, Some("fixture-key")),
            expected,
            "{method} {path}"
        );
    }
}

#[test]
fn public_audit_sampling_retains_invalid_identity_and_non_operational_requests() {
    let policy = RequestAuditPolicy::new(true);
    let mut row = ActivityRecord::new(ActivityAction::Read, ActivityOutcome::Succeeded)
        .by(SubjectId::new("fixture"));
    let route = Some("/api/v1/sandboxes/{id}");
    for id in [
        "",
        "act_",
        "act_malformed",
        "00000000-0000-4000-8000-000000000001",
    ] {
        row.id = ActivityId(id.into());
        assert!(
            policy.retain(&Method::GET, route, StatusCode::OK, &row),
            "{id}"
        );
    }
    row.id = ActivityId("act_00000000-0000-4000-8000-000000000001".into());
    assert!(!policy.retain(&Method::GET, route, StatusCode::OK, &row));
    assert!(policy.retain(&Method::GET, route, StatusCode::CREATED, &row));
    assert!(policy.retain(&Method::POST, route, StatusCode::OK, &row));
    assert!(policy.retain(
        &Method::GET,
        Some("/api/v1/sandboxes/live"),
        StatusCode::OK,
        &row
    ));
    row.id = ActivityId("act_00000000-0000-4000-8000-000000000010".into());
    assert!(policy.retain(
        &Method::HEAD,
        Some("/api/v1/workspaces/{id}"),
        StatusCode::OK,
        &row
    ));
}

#[test]
fn public_response_preserves_empty_string_parts_and_ignores_non_strings() {
    let response = json!({"output":[
        {"type":"message","content":[
            {"type":"output_text","text":""},
            {"type":"output_text","text":5},
            {"type":"thought","text":"ignored"},
            {"type":"output_text","text":"follow-up"},
            {"type":"output_text","text":""}
        ]},
        {"type":"tool","content":[{"type":"output_text","text":"ignored"}]}
    ]});
    assert_eq!(response_text(&response), "\n\nfollow-up\n\n");
}
