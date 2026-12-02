use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn fresh_father_event_reaches_login_with_verified_durable_context_without_model_turn() {
    let mongo = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let database = format!("cma_father_context_test_{}", uuid::Uuid::new_v4().simple());
    let encryption = AuthEncryptionKey::from_base64(&STANDARD.encode([31; 32])).unwrap();
    let contexts = Arc::new(
        MongoBotSetupContextStore::open(&mongo, &database, "fixture", &encryption)
            .await
            .unwrap(),
    );
    let setups = Arc::new(
        MongoBotSetupStore::open(&mongo, &database, "fixture", &encryption)
            .await
            .unwrap(),
    );
    let backend = Backend {
        blob: Default::default(),
        contexts: Arc::new(Mutex::new(contexts.clone())),
        model_calls: Default::default(),
    };
    let (provider, provider_task) = serve(
        Router::new()
            .route("/api/v1/gateway/channel-records/{id}", get(record))
            .route(
                "/api/v1/cmaeg/bindings/{binding}/conversations/{conversation}/events/{event}",
                get(retained),
            )
            .route("/api/v2/responses", axum::routing::post(model))
            .with_state(backend.clone()),
    )
    .await;
    let keys = Arc::new(MasterKeyRing::parse(&format!("1:{}", STANDARD.encode([41; 32]))).unwrap());
    let mut definition: ChannelDefinition = serde_json::from_str(include_str!(
        "../../../../cmaeg-core/tests/fixtures/channel.json"
    ))
    .unwrap();
    definition.record_id = uuid::Uuid::new_v4().to_string().parse().unwrap();
    definition.provider.binding_id = BINDING.parse().unwrap();
    definition.secrets.agent_key_hash = format!("sha256:{:x}", Sha256::digest(KEY.as_bytes()));
    definition.secrets.provider_credential = Some(cmaeg_core::channel::Secret::new(KEY));
    definition.profile_digest = definition.profile.digest();
    let pointer = ChannelPointer {
        v: 1,
        record_id: definition.record_id.clone(),
        record_url: format!(
            "{provider}/api/v1/gateway/channel-records/{}",
            definition.record_id
        ),
    };
    let channel = pointer.seal_id(&keys).unwrap();
    *backend.blob.lock().unwrap() =
        seal_blob(&keys, definition.to_blob_json().to_string().as_bytes()).unwrap();
    let mut activity: Activity = serde_json::from_str(include_str!(
        "../../../../cmaeg-core/tests/fixtures/activity.json"
    ))
    .unwrap();
    if let cmaeg_core::activity::ActivityKind::Message { text, .. } = &mut activity.kind {
        *text = "x".repeat(32 * 1024);
    }
    let partition = activity.partition_key(&definition.partition);
    let conversation = ConversationId::derive(&keys, &channel, 1, &partition);
    let expiry = mongodb::bson::DateTime::now().timestamp_millis() / 1000 + 1800;
    let payload = EventRefPayload {
        telegram_admission: None,
        v: 1,
        activity_sha256: Some(activity_digest(&activity)),
        channel_id: channel.clone(),
        record_id: pointer.record_id.clone(),
        event_id: activity.event_id.clone(),
        partition_key: partition,
        conversation_id: conversation.clone(),
        expires_at: expiry,
        reply: ReplyAddress::None,
        consumer: None,
        lineage: None,
    };
    let reference = EventRef::seal(&payload, &keys).unwrap();
    assert!(reference.as_str().len() < 4096);
    let (gateway_url, gateway_task) =
        serve(cmaeg::http::tools::router(gateway(&provider, keys.clone()))).await;
    let (cma, cma_task) = serve(advance_router(setups, contexts.clone(), &gateway_url)).await;
    let http = reqwest::Client::new();
    let context_url = format!("{gateway_url}/v1/events/{}/context", reference.as_str());
    assert_eq!(
        http.get(&context_url)
            .bearer_auth(KEY)
            .send()
            .await
            .unwrap()
            .status(),
        503,
        "fresh event has no provider command context"
    );
    let body = json!({"event_ref":reference,"activity":activity});
    let response = http
        .post(format!("{cma}/api/v1/bot-setups/advance"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let view: Value = response.json().await.unwrap();
    assert_eq!(view["step"], "login");
    assert_eq!(
        view["identity"]["login_url"],
        "https://identity.example/login"
    );
    assert_eq!(backend.model_calls.load(Ordering::SeqCst), 0);
    for (path, forged) in [
        ("actor", json!({"id":"another-user","kind":"human"})),
        (
            "kind",
            json!({"type":"message","text":"forged","mentions_bot":true}),
        ),
        ("source", json!({"type":"custom"})),
    ] {
        let mut forged_body = body.clone();
        forged_body["activity"][path] = forged;
        assert!(!http
            .post(format!("{cma}/api/v1/bot-setups/advance"))
            .json(&forged_body)
            .send()
            .await
            .unwrap()
            .status()
            .is_success());
    }
    assert_eq!(
        http.post(&context_url)
            .bearer_auth("nyxid_ag_other_fixture_1234567890")
            .json(&activity)
            .send()
            .await
            .unwrap()
            .status(),
        403
    );
    let mut expired = payload;
    expired.expires_at = 1;
    let expired = EventRef::seal(&expired, &keys).unwrap();
    assert_eq!(
        http.post(format!(
            "{gateway_url}/v1/events/{}/context",
            expired.as_str()
        ))
        .bearer_auth(KEY)
        .json(&activity)
        .send()
        .await
        .unwrap()
        .status(),
        410
    );

    // Restart both workflow storage and gateway: no provider command is admitted.
    cma_task.abort();
    gateway_task.abort();
    drop(contexts);
    let reopened = Arc::new(
        MongoBotSetupContextStore::open(&mongo, &database, "fixture", &encryption)
            .await
            .unwrap(),
    );
    *backend.contexts.lock().unwrap() = reopened.clone();
    let (gateway_url, gateway_task) =
        serve(cmaeg::http::tools::router(gateway(&provider, keys))).await;
    let response = http
        .get(format!(
            "{gateway_url}/v1/events/{}/context",
            reference.as_str()
        ))
        .bearer_auth(KEY)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let restored: Value = response.json().await.unwrap();
    assert_eq!(
        restored["activity"]["kind"]["text"].as_str().unwrap().len(),
        32 * 1024
    );
    assert_eq!(restored["activity_verified"], true);
    assert!(reopened
        .get(
            "another-binding",
            conversation.as_str(),
            activity.event_id.as_str()
        )
        .await
        .unwrap()
        .is_none());
    let setups = Arc::new(
        MongoBotSetupStore::open(&mongo, &database, "fixture", &encryption)
            .await
            .unwrap(),
    );
    let (cma, cma_task) = serve(advance_router(setups, reopened.clone(), &gateway_url)).await;
    let duplicate: Value = http
        .post(format!("{cma}/api/v1/bot-setups/advance"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(duplicate["setup_id"], view["setup_id"]);
    assert_eq!(duplicate["revision"], view["revision"]);
    assert_eq!(backend.model_calls.load(Ordering::SeqCst), 0);
    // The agent uses the retained, signed event and a separate typed operation.
    // Multiple operations in one model turn must not consume the human event.
    let action_url = format!("{cma}/api/v1/bot-setups/actions");
    let read: Value = http
        .post(&action_url)
        .json(&json!({"event_ref":reference,"request":{
            "request_id":"agent-view", "action":{"type":"view"}
        }}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(read["setup_id"], view["setup_id"]);
    let draft = json!({"event_ref":reference,"request":{
        "request_id":"agent-name",
        "expected":{"setup_id":read["setup_id"],"revision":read["revision"]},
        "action":{"type":"draft","draft":{"name":"Paper assistant","instructions":"Explain papers."}}
    }});
    let drafted = http.post(&action_url).json(&draft).send().await.unwrap();
    assert_eq!(drafted.status(), 200);
    let drafted: Value = drafted.json().await.unwrap();
    assert_eq!(drafted["name"], "Paper assistant");
    let replayed: Value = http
        .post(&action_url)
        .json(&draft)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(replayed["revision"], drafted["revision"]);
    let mut altered = draft.clone();
    altered["request"]["action"]["draft"]["name"] = "Different name".into();
    assert_eq!(
        http.post(&action_url)
            .json(&altered)
            .send()
            .await
            .unwrap()
            .status(),
        409
    );
    let mut forged = draft;
    forged["activity"] = json!({"actor":{"id":"another-user"}});
    assert_eq!(
        http.post(&action_url)
            .json(&forged)
            .send()
            .await
            .unwrap()
            .status(),
        422
    );
    let records = mongo
        .database(&database)
        .collection::<mongodb::bson::Document>("bot_setup_contexts");
    let raw = records
        .find_one(mongodb::bson::doc! {})
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{raw:?}").contains(&"x".repeat(100)));
    assert!(!format!("{raw:?}").contains(reference.as_str()));
    gateway_task.abort();
    cma_task.abort();
    provider_task.abort();
    mongo.database(&database).drop().await.unwrap();
}
