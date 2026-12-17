use super::{outbox::RecordingLauncher, *};
use axum::routing::post;

#[derive(Clone)]
struct TelegramWebhookMock {
    url: Arc<Mutex<String>>,
    methods: Arc<Mutex<Vec<String>>>,
}

async fn start_telegram_webhook_mock(
    webhook_url: String,
) -> (String, Arc<Mutex<Vec<String>>>, tokio::task::JoinHandle<()>) {
    let methods = Arc::new(Mutex::new(Vec::<String>::new()));
    let state = TelegramWebhookMock {
        url: Arc::new(Mutex::new(webhook_url)),
        methods: methods.clone(),
    };
    let app = Router::new()
        .route(
            "/{token}/{method}",
            post(
                |State(mock): State<TelegramWebhookMock>,
                 Path((_token, method)): Path<(String, String)>| async move {
                    mock.methods.lock().unwrap().push(method.clone());
                    let result = match method.as_str() {
                        "getWebhookInfo" => json!({"url": mock.url.lock().unwrap().clone()}),
                        "deleteWebhook" => {
                            mock.url.lock().unwrap().clear();
                            json!(true)
                        }
                        _ => json!(true),
                    };
                    Json(json!({"ok": true, "result": result}))
                },
            ),
        )
        .with_state(state);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (base, methods, task)
}

#[tokio::test]
async fn healthy_active_connection_performs_one_get_and_skips_replica_heads() {
    let mut fixture = Fixture::new().await;
    let mut healthy = connection("alice", false);
    healthy.status = Status::Ready;
    healthy.notified = true;
    healthy.channel_record = Some(uuid::Uuid::new_v4().to_string());
    healthy.channel_id = Some("cmaeg1.ch.active".into());
    healthy.webhook_retiring = false;
    fixture
        .store()
        .save_connection(&healthy, None)
        .await
        .unwrap();
    retain_bound_channel(&fixture, &healthy, Some(&healthy.id));

    let replica_id = uuid::Uuid::new_v4().to_string();
    fixture.peer.rows.lock().unwrap().insert(
        replica_id.clone(),
        Retained {
            owner: "alice".into(),
            blob: STANDARD.encode(b"replica-partition-blob"),
            version: 1,
        },
    );
    fixture.records_override = Some(
        fixture
            .records()
            .with_replica_discovery_ids([replica_id.clone()]),
    );
    let service = fixture.service();
    let launcher = RecordingLauncher::default();
    fixture.peer.get_counts.lock().unwrap().clear();

    let mut cursor = None;
    service
        .completion_step(&mut cursor, &launcher)
        .await
        .unwrap();
    assert!(cursor.is_none());
    let counts = fixture.peer.get_counts.lock().unwrap().clone();
    assert_eq!(
        counts.get(&healthy.id).copied(),
        Some(1),
        "healthy active connection must perform exactly 1 connection GET, got {counts:?}"
    );
    assert_eq!(
        counts.get(&replica_id).copied().unwrap_or(0),
        0,
        "replica discovery heads must be skipped before GET"
    );

    // Owner list also skips replica heads without GETting them.
    fixture.peer.get_counts.lock().unwrap().clear();
    let (listed, next) = service.list(&owner("alice", false), None).await.unwrap();
    assert!(listed.is_empty());
    assert!(next.is_none());
    assert_eq!(
        fixture
            .peer
            .get_counts
            .lock()
            .unwrap()
            .get(&replica_id)
            .copied()
            .unwrap_or(0),
        0
    );
}

#[tokio::test]
async fn discovery_page_preserves_raw_cursor_when_full_page_is_all_replicas() {
    let mut fixture = Fixture::new().await;
    let mut ids = Vec::with_capacity(105);
    for idx in 1..=105_u16 {
        let id = format!("00000000-0000-4000-8000-{idx:012x}");
        fixture.peer.rows.lock().unwrap().insert(
            id.clone(),
            Retained {
                owner: "replica-owner".into(),
                blob: STANDARD.encode(b"replica-doc"),
                version: 1,
            },
        );
        ids.push(id);
    }
    fixture.records_override = Some(fixture.records().with_replica_discovery_ids(ids.clone()));
    let store = fixture.store();
    let (first_heads, first_next) = store.discovery_page(None, None).await.unwrap();
    assert!(first_heads.is_empty());
    assert_eq!(first_next.as_deref(), Some(ids[99].as_str()));

    let (second_heads, second_next) = store
        .discovery_page(None, first_next.as_deref())
        .await
        .unwrap();
    assert!(second_heads.is_empty());
    assert!(second_next.is_none());
    assert!(fixture.peer.get_counts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn deleted_channel_and_webhook_retiring_still_reload_and_clean_up() {
    for retiring_initially in [false, true] {
        let fixture = Fixture::new().await;
        let channel_id = "cmaeg1.ch.deleted-target";
        let webhook_url = format!("https://gateway.example/v1/telegram/{channel_id}");
        let (tg_base, methods, tg_task) = start_telegram_webhook_mock(webhook_url).await;

        let mut record = connection("alice", false);
        record.status = if retiring_initially {
            Status::Cancelled
        } else {
            Status::Ready
        };
        record.notified = true;
        record.channel_record = Some(uuid::Uuid::new_v4().to_string());
        record.channel_id = Some(channel_id.into());
        record.webhook_retiring = retiring_initially;
        fixture
            .store()
            .save_connection(&record, None)
            .await
            .unwrap();
        if retiring_initially {
            fixture
                .store()
                .claim_bot("9901", "alice", &record.id)
                .await
                .unwrap();
        }

        let mut service = fixture.service();
        service.management.telegram = Some(Arc::new(
            crate::telegram::TelegramClient::new(&tg_base, Duration::from_secs(2)).unwrap(),
        ));
        let launcher = RecordingLauncher::default();
        fixture.peer.get_counts.lock().unwrap().clear();

        let mut cursor = None;
        service
            .completion_step(&mut cursor, &launcher)
            .await
            .unwrap();
        assert!(cursor.is_none());

        let called = methods.lock().unwrap().clone();
        assert!(
            called.iter().any(|method| method == "deleteWebhook"),
            "expected deleteWebhook call, got {called:?}"
        );
        assert!(
            fixture
                .peer
                .get_counts
                .lock()
                .unwrap()
                .get(&record.id)
                .copied()
                .unwrap_or(0)
                >= 2,
            "mutated connection must reload after retirement"
        );
        let (updated, version) = fixture.store().connection(&record.id).await.unwrap();
        assert!(version > 1);
        assert!(updated.channel_record.is_none());
        assert!(updated.channel_id.is_none());
        assert!(!updated.webhook_retiring);
        if retiring_initially {
            let (claim, _) = fixture
                .store()
                .load(&index_id("platform-bot", &["telegram", "9901"]))
                .await
                .unwrap();
            assert!(matches!(claim, Stored::BotClaim(value) if value.released));
        }
        tg_task.abort();
    }
}
