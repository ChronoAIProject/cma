use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use cma_gateway::gateway::client::{GatewayClient, GatewayEndpoints};
use layer2_core::{
    bots::{Bot, BotError},
    resource_access::ResourceOwner,
    SubjectId,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

fn bot() -> Bot {
    let agent = json!({
        "profile_id":"agp_fixture", "revision":1, "digest":"fixture",
        "content":{"model":"fixture","thinking_effort":"medium","permission_level":"guarded",
            "skills":[],"system_prompt":""},
        "published_at":"2026-01-01T00:00:00Z"
    });
    let sandbox = json!({
        "profile_id":"sbp_fixture","revision":1,"digest":"fixture",
        "content":{"cpu_millis":1000,"memory_mib":2048,"nyxid_services":[],
            "agent_provider":"codex","model_access":"chronoai_managed","max_workspaces":1,
            "max_agents_per_workspace":1,"workspace_profiles":[],"software_install_commands":[],
            "environment_variables":[]},
        "published_at":"2026-01-01T00:00:00Z"
    });
    let workspace = json!({
        "profile_id":"wkp_fixture","revision":1,"digest":"fixture",
        "content":{"name":"fixture","location":{"type":"directory","name":"fixture"},
            "setup_commands":[],"agent_profiles":[]},
        "published_at":"2026-01-01T00:00:00Z"
    });
    serde_json::from_value(json!({
        "bot_id":"bot_fixture","owner":"member-id",
        "request":{"name":"Fixture","connection_ref":"connection_fixture",
            "profile":{"id":"agp_fixture","revision":1},
            "admission":{"type":"all"},"reply":{"auto_final":true,"ack_after_ms":0}},
        "profiles":{"event_worker_profile":{"reference":{"id":"event_fixture","revision":1},
            "snapshot":{"fixture":"pin"},"digest":"fixture"},
            "resolved_model":"fixture","agent":agent,"sandbox":sandbox,"workspace":workspace},
        "provider":"cma_codex","record_id":"record_fixture","resources":{},
        "state":"active","generation":1,"revision":1,"creation_key_hash":"fixture",
        "request_fingerprint":"fixture","created_at":"2026-01-01T00:00:00Z",
        "updated_at":"2026-01-01T00:00:00Z"
    }))
    .unwrap()
}

#[tokio::test]
async fn channel_observation_requires_exact_binding_owner_record_version_and_level() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let channel = json!({
        "channel_id":"channel_fixture","record_id":"record_fixture","version":1,
        "provider":{"slug":"cma_codex","binding_id":"binding_fixture","level":"l2","refused":[]},
        "endpoints":{"nyxid_callback_url":format!("{base}/v1/callbacks/channel_fixture"),
            "custom_event_url":format!("{base}/v1/channels/channel_fixture/events")},
        "definition":{"record_id":"record_fixture","owner":{"kind":"human","subject":"member-id"},
            "profile":{"fixture":"pin"},"sources":[],"connection_ref":"connection_fixture",
            "secrets":{"agent_key_hash":"sha256:fixture"}}
    });
    let response = Arc::new(Mutex::new(channel.clone()));
    let app = Router::new()
        .route(
            "/v1/channel-records/record_fixture",
            get(|State(value): State<Arc<Mutex<Value>>>| async move {
                (
                    StatusCode::OK,
                    [("cmaeg-protocol-version", "1")],
                    Json(value.lock().unwrap().clone()),
                )
            }),
        )
        .with_state(response.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = GatewayClient::new(
        reqwest::Client::new(),
        GatewayEndpoints {
            base_url: &base,
            public_url: &base,
            public_api_url: &base,
            public_api_aliases: &[],
        },
        "https://identity.example".into(),
    )
    .unwrap();
    let bot = bot();
    assert_eq!(
        bot.resource_owner(),
        ResourceOwner::Person {
            subject: SubjectId::new("member-id")
        }
    );
    let found = client
        .channel("fixture-grant", &bot)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.channel.binding_id, "binding_fixture");
    assert_eq!(found.channel.record_id, "record_fixture");
    assert_eq!(found.channel.level, "l2");
    assert_eq!(found.channel.version, 1);
    assert_eq!(found.agent_key_hash, "fixture");
    assert_eq!(found.route_key_id, "");
    assert!(found.route_ids.is_empty());

    for (path, wrong) in [
        ("/record_id", json!("other")),
        ("/definition/record_id", json!("other")),
        ("/definition/owner/subject", json!("other")),
        ("/definition/owner/kind", json!("organization")),
        ("/definition/connection_ref", json!("other")),
        ("/definition/profile", json!({"fixture":"other"})),
        ("/provider/slug", json!("other")),
        ("/provider/level", json!("l0")),
        ("/provider/level", json!("l6")),
        ("/version", json!(0)),
        ("/channel_id", json!("")),
        ("/channel_id", json!("a".repeat(513))),
    ] {
        let mut broken = channel.clone();
        *broken.pointer_mut(path).unwrap() = wrong;
        *response.lock().unwrap() = broken;
        assert!(
            matches!(
                client.channel("fixture-grant", &bot).await,
                Err(BotError::Unavailable)
            ),
            "{path}"
        );
    }
    server.abort();
}

#[tokio::test(start_paused = true)]
async fn effect_reservation_requires_exact_work_and_a_live_deadline() {
    use cma_gateway::gateway::EffectAdmission;
    use layer2_core::bots::{BotEffect, BotOperation, BotWork};
    use std::time::{Duration, SystemTime};

    let mut bot = bot();
    assert!(matches!(
        EffectAdmission::from_bot(&bot),
        Err(BotError::Conflict)
    ));
    bot.work = Some(BotWork {
        id: "work_fixture".into(),
        operation: BotOperation::Create,
        step: "channel".into(),
        generation: 1,
        holder: Some("worker_fixture".into()),
        expires_at: None,
        effect_protocol: 0,
        effect: None,
    });
    assert!(matches!(EffectAdmission::from_bot(&bot), Ok(None)));

    let work = bot.work.as_mut().unwrap();
    work.effect_protocol = 2;
    assert!(matches!(
        EffectAdmission::from_bot(&bot),
        Err(BotError::Conflict)
    ));
    bot.work.as_mut().unwrap().effect_protocol = 1;
    assert!(matches!(
        EffectAdmission::from_bot(&bot),
        Err(BotError::Conflict)
    ));
    bot.work.as_mut().unwrap().effect = Some(BotEffect {
        id: "effect_fixture".into(),
        step: "channel".into(),
        deadline: layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(30)),
    });
    let admitted = EffectAdmission::from_bot(&bot).unwrap().unwrap();
    assert_eq!(admitted.check(&bot), Ok(()));
    let mut different = bot.clone();
    different.work.as_mut().unwrap().generation = 2;
    assert_eq!(admitted.check(&different), Err(BotError::Conflict));
    let mut different = bot.clone();
    different.bot_id = "bot_other".into();
    assert_eq!(admitted.check(&different), Err(BotError::Conflict));
    tokio::time::advance(Duration::from_secs(30)).await;
    assert_eq!(admitted.check(&bot), Err(BotError::Conflict));
}
