use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use cma_gateway::gateway::client::{GatewayClient, GatewayEndpoints};
use layer2_core::{
    bots::{Bot, BotError},
    resource_access::ResourceOwner,
    SubjectId,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

mod route_custody;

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
        "provider":"cma_codex","record_id":"record_fixture","resources":{"credentials":{}},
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
    let owner_header = Arc::new(Mutex::new(None));
    let app = Router::new()
        .route(
            "/v1/channel-records/record_fixture",
            get(
                |State((value, recorded)): State<(
                    Arc<Mutex<Value>>,
                    Arc<Mutex<Option<String>>>,
                )>,
                 headers: axum::http::HeaderMap| async move {
                    *recorded.lock().unwrap() = headers
                        .get("x-cmaeg-owner")
                        .map(|header| header.to_str().unwrap().to_owned());
                    (
                        StatusCode::OK,
                        [("cmaeg-protocol-version", "1")],
                        Json(value.lock().unwrap().clone()),
                    )
                },
            ),
        )
        .with_state((response.clone(), owner_header.clone()));
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let alias = "https://alias.example";
    let client = GatewayClient::new(
        reqwest::Client::new(),
        GatewayEndpoints {
            base_url: &base,
            public_url: alias,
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
    assert_eq!(*owner_header.lock().unwrap(), None);

    let mut organization = bot.clone();
    organization.ownership = Some(
        serde_json::from_value(json!({
            "owner": {"kind": "organization", "subject": "member-id"},
            "created_by": {"kind": "human", "subject": "fixture-creator"},
            "credential_subject": "credential-subject",
        }))
        .unwrap(),
    );
    assert_eq!(
        client
            .channel("fixture-grant", &organization)
            .await
            .unwrap_err(),
        BotError::Unavailable
    );
    assert_eq!(owner_header.lock().unwrap().as_deref(), Some("member-id"));
    let mut owned = channel.clone();
    owned["definition"]["owner"]["kind"] = json!("organization");
    *response.lock().unwrap() = owned;
    assert!(client
        .channel("fixture-grant", &organization)
        .await
        .unwrap()
        .is_some());
    assert_eq!(owner_header.lock().unwrap().as_deref(), Some("member-id"));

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
        ("/provider/level", json!("l２")),
        ("/provider/level", json!("l2 ")),
        ("/provider/level", json!("L2")),
        ("/version", json!(0)),
        ("/channel_id", json!("")),
        ("/channel_id", json!("a".repeat(513))),
        (
            "/endpoints/nyxid_callback_url",
            json!(format!("{alias}/v1/callbacks/channel_fixture")),
        ),
        (
            "/endpoints/custom_event_url",
            json!(format!("{alias}/v1/channels/channel_fixture/events")),
        ),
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
    let mut bot = bot;
    bot.request.connection_ref = None;
    let mut relay = channel;
    relay["definition"]["connection_ref"] = Value::Null;
    relay["definition"]["sources"] = json!([{
        "type":"nyxid_relay", "issuer":"https://identity.example",
        "key_id":"retained-key", "route_ids":["route-b","route-a"], "platform":"telegram-new"
    }]);
    *response.lock().unwrap() = relay.clone();
    let found = client
        .channel("fixture-grant", &bot)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.agent_key_hash, "fixture");
    assert_eq!(found.route_key_id, "retained-key");
    assert_eq!(found.route_ids, ["route-b", "route-a"]);
    for (path, wrong) in [
        ("/definition/sources/0/type", json!("nyxid_relay ")),
        (
            "/definition/sources/0/issuer",
            json!("https://identity.example/"),
        ),
        ("/definition/sources/0/platform", json!("Telegram")),
        (
            "/definition/secrets/agent_key_hash",
            json!("SHA256:fixture"),
        ),
        ("/definition/secrets/agent_key_hash", json!("sha256")),
    ] {
        let mut broken = relay.clone();
        *broken.pointer_mut(path).unwrap() = wrong;
        *response.lock().unwrap() = broken;
        assert_eq!(
            client.channel("fixture-grant", &bot).await.unwrap_err(),
            BotError::Unavailable,
            "{path}"
        );
    }
    relay["definition"]["secrets"]["agent_key_hash"] = "sha256:".into();
    *response.lock().unwrap() = relay;
    assert_eq!(
        client
            .channel("fixture-grant", &bot)
            .await
            .unwrap()
            .unwrap()
            .agent_key_hash,
        ""
    );
    server.abort();
}

#[tokio::test]
async fn credential_selection_refuses_connection_keys_and_missing_relay_keys_before_post() {
    use layer2_core::{bots::BotSecrets, sandbox::binding::ProvidedCredential};
    let calls = Arc::new(Mutex::new(0u32));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .fallback(|State(calls): State<Arc<Mutex<u32>>>| async move {
            *calls.lock().unwrap() += 1;
            StatusCode::BAD_REQUEST
        })
        .with_state(calls.clone());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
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
    let mut bot = bot();
    let secrets = BotSecrets {
        agent: ProvidedCredential::new("fixture".into()).unwrap(),
        route: None,
    };
    bot.resources.credentials.route_key_hash = Some("retained".into());
    assert!(matches!(
        client
            .create_with_admission("fixture", &bot, &secrets, None, None)
            .await,
        Err(BotError::Conflict)
    ));
    bot.resources.credentials.route_key_hash = None;
    bot.resources.credentials.route_key_id = Some("retained".into());
    assert!(matches!(
        client
            .create_with_admission("fixture", &bot, &secrets, None, None)
            .await,
        Err(BotError::Conflict)
    ));
    bot.resources.credentials.route_key_id = None;
    bot.request.connection_ref = None;
    assert!(matches!(
        client
            .create_with_admission("fixture", &bot, &secrets, None, None)
            .await,
        Err(BotError::Unavailable)
    ));
    assert_eq!(*calls.lock().unwrap(), 0);
    task.abort();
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
    different.work.as_mut().unwrap().effect.as_mut().unwrap().id = "other-effect".into();
    assert_eq!(admitted.check(&different), Err(BotError::Conflict));
    let mut different = bot.clone();
    different.bot_id = "bot_other".into();
    assert_eq!(admitted.check(&different), Err(BotError::Conflict));
    tokio::time::advance(Duration::from_secs(30)).await;
    assert_eq!(admitted.check(&bot), Err(BotError::Conflict));
}

#[tokio::test]
async fn provider_observations_require_exact_bot_route_and_inventory() {
    use cma_gateway::gateway::nyxid::{NyxidClient, Route};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let bot_doc = json!({
        "id":"bot-provider", "user_id":"member-id", "platform":"telegram",
        "platform_bot_username":"fixture", "is_active":true,
    });
    let api = Arc::new(Mutex::new(bot_doc.clone()));
    let server = tokio::spawn({
        let api = api.clone();
        async move {
            axum::serve(
                listener,
                Router::new()
                    .fallback(|State(value): State<Arc<Mutex<Value>>>| async move {
                        Json(value.lock().unwrap().clone())
                    })
                    .with_state(api),
            )
            .await
            .unwrap();
        }
    });
    let client = NyxidClient {
        http: reqwest::Client::new(),
        base,
    };
    let mut bot = bot();
    bot.request.external_bot_id = "bot-provider".into();
    assert_eq!(
        serde_json::to_value(client.bot("fixture-grant", &bot).await.unwrap()).unwrap(),
        bot_doc
    );
    for (field, wrong) in [
        ("id", json!("other")),
        ("user_id", json!("other")),
        ("platform", json!("other")),
        ("is_active", json!(false)),
    ] {
        let mut changed = bot_doc.clone();
        changed[field] = wrong;
        *api.lock().unwrap() = changed;
        assert!(
            matches!(
                client.bot("fixture-grant", &bot).await,
                Err(BotError::Forbidden)
            ),
            "{field}"
        );
    }
    let route_doc = json!({
        "id":"route-fixture", "channel_bot_id":"bot-provider", "platform":"telegram-new",
        "agent_api_key_id":"key-fixture", "platform_conversation_id":"*",
        "default_agent":true, "is_active":true,
    });
    let route: Route = serde_json::from_value(route_doc.clone()).unwrap();
    let keys = ["key-fixture".into()];
    assert_eq!(route.require(&bot, &keys), Ok(()));
    assert_eq!(
        route.require(&bot, &["key-other".into()]),
        Err(BotError::Invalid(
            "route ownership or routing conflicts with this bot".into()
        ))
    );
    assert_eq!(
        route.require(&bot, &["other".into(), "key-fixture".into()]),
        Ok(())
    );
    assert!(matches!(
        route.require(&bot, &[]),
        Err(BotError::Invalid(_))
    ));
    for (field, wrong) in [
        ("channel_bot_id", json!("other")),
        ("channel_bot_id", Value::Null),
        ("platform", json!("other")),
        ("agent_api_key_id", json!("other")),
        ("platform_conversation_id", json!("private")),
        ("default_agent", json!(false)),
    ] {
        let mut changed = route_doc.clone();
        changed[field] = wrong;
        let observed: Route = serde_json::from_value(changed).unwrap();
        assert!(
            matches!(observed.require(&bot, &keys), Err(BotError::Invalid(_))),
            "{field}"
        );
    }
    let mut additive = route_doc.clone();
    additive["provider_note"] = "ignored".into();
    *api.lock().unwrap() = json!({"conversations":[additive], "total":1});
    assert_eq!(
        serde_json::to_value(&client.routes("fixture-grant").await.unwrap()[0]).unwrap(),
        route_doc
    );
    for invalid in [".", "..", "private/key", "é"] {
        let mut row = route_doc.clone();
        row["id"] = invalid.into();
        *api.lock().unwrap() = json!({"conversations":[row], "total":1});
        assert_eq!(
            client.routes("fixture-grant").await.err(),
            Some(BotError::Unavailable)
        );
    }
    *api.lock().unwrap() =
        json!({"conversations":[route_doc.clone(), route_doc.clone()], "total":2});
    assert_eq!(
        client.routes("fixture-grant").await.err(),
        Some(BotError::Unavailable)
    );
    *api.lock().unwrap() = json!({"conversations":[route_doc.clone()], "total":2});
    assert!(matches!(
        client.routes("fixture-grant").await,
        Err(BotError::Unavailable)
    ));
    let items = (0..=1000)
        .map(|i| {
            let mut row = route_doc.clone();
            row["id"] = format!("route-{i}").into();
            row
        })
        .collect::<Vec<_>>();
    *api.lock().unwrap() = json!({"conversations":&items[..1000], "total":1000});
    assert_eq!(client.routes("fixture-grant").await.unwrap().len(), 1000);
    *api.lock().unwrap() = json!({"conversations":items, "total":1001});
    assert!(matches!(
        client.routes("fixture-grant").await,
        Err(BotError::Unavailable)
    ));
    server.abort();
}

#[tokio::test]
async fn provider_key_observation_requires_exact_owner_and_route_custody() {
    use cma_gateway::gateway::nyxid::NyxidClient;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let key = json!({
        "id":"key-fixture", "name":"cma:bot:bot_fixture:route:1","is_active":true,
        "scopes":"proxy read","allowed_service_ids":[],"allowed_node_ids":[],
        "allow_all_services":false,"allow_all_nodes":false,
        "credential_source":{"type":"personal"},"platform":"generic",
        "purpose":"general","scheduled_write_enabled":false
    });
    let api = Arc::new(Mutex::new(key.clone()));
    let server = tokio::spawn({
        let api = api.clone();
        async move {
            axum::serve(
                listener,
                Router::new()
                    .fallback(|State(value): State<Arc<Mutex<Value>>>| async move {
                        Json(value.lock().unwrap().clone())
                    })
                    .with_state(api),
            )
            .await
            .unwrap();
        }
    });
    let client = NyxidClient {
        http: reqwest::Client::new(),
        base,
    };
    let bot = bot();
    assert_eq!(
        client
            .owned_key("fixture", &bot, "key-fixture")
            .await
            .unwrap()
            .id,
        "key-fixture"
    );
    for (field, wrong) in [
        ("name", json!("cma:bot:bot_fixture:route:0")),
        ("name", json!("cma:bot:bot_fixture:route:2")),
        ("name", json!("cma:bot:bot_fixture:route:01")),
        ("name", json!("cma:bot:bot_fixture:route:+1")),
        ("name", json!("cma:bot:bot_fixture:route:1:0")),
        (
            "name",
            json!("cma:bot:bot_fixture:route:18446744073709551616"),
        ),
        ("name", json!("cma:bot:bot_fixture-other:route:1")),
        ("name", json!("CMA:bot:bot_fixture:route:1")),
        ("name", json!("cma:bot:bot_fixture:Route:1")),
        ("name", json!("cma:bot:other:route:1")),
        (
            "credential_source",
            json!({"type":"org","org_id":"member-id"}),
        ),
        ("scopes", json!("proxy write")),
        ("allow_all_services", json!(true)),
        ("allow_all_nodes", json!(true)),
        ("allow_auto_connected_services", json!(true)),
        ("allowed_service_ids", json!(["service-fixture"])),
        ("allowed_node_ids", json!(["node-fixture"])),
        ("platform", json!("telegram")),
        ("purpose", json!("other")),
        ("scheduled_write_enabled", json!(true)),
        ("bindings_count", json!(1)),
    ] {
        let mut invalid = key.clone();
        invalid[field] = wrong;
        *api.lock().unwrap() = invalid;
        assert!(
            matches!(
                client.owned_key("fixture", &bot, "key-fixture").await,
                Err(BotError::Forbidden)
            ),
            "{field}"
        );
    }
    let mut newest = bot.clone();
    newest.generation = u64::MAX;
    let rendered = cma_gateway::gateway::keys::name(&newest, layer2_core::bots::BotKeyRole::Route);
    assert_eq!(rendered, "cma:bot:bot_fixture:route:18446744073709551615");
    let mut latest = key.clone();
    latest["name"] = rendered.into();
    *api.lock().unwrap() = latest;
    assert!(client
        .owned_key("fixture", &newest, "key-fixture")
        .await
        .is_ok());
    assert_eq!(
        cma_gateway::gateway::keys::name(&bot, layer2_core::bots::BotKeyRole::Agent),
        "cma:bot:bot_fixture:agent:1",
    );
    let mut agent = key;
    agent["name"] = "cma:bot:bot_fixture:agent:1".into();
    agent["allowed_node_ids"] = json!(["node-a", "node.b"]);
    *api.lock().unwrap() = agent.clone();
    assert!(client
        .owned_key("fixture", &bot, "key-fixture")
        .await
        .is_ok());
    for nodes in [json!(["node-a", "node-a"]), json!(["node-a", ".."])] {
        agent["allowed_node_ids"] = nodes;
        *api.lock().unwrap() = agent.clone();
        assert_eq!(
            client.owned_key("fixture", &bot, "key-fixture").await.err(),
            Some(BotError::Forbidden),
        );
    }
    agent["allowed_node_ids"] = json!([]);
    let mut inactive = agent.clone();
    inactive["id"] = "inactive".into();
    inactive["is_active"] = false.into();
    inactive["scopes"] = "invalid".into();
    let mut other = agent.clone();
    other["id"] = "other".into();
    other["name"] = "cma:bot:someone_else:agent:1".into();
    let mut future = agent.clone();
    future["id"] = "future".into();
    future["name"] = "cma:bot:bot_fixture:agent:2".into();
    *api.lock().unwrap() = json!({"keys":[inactive, other, future, agent]});
    let owned = client.owned_keys("fixture", &bot).await.unwrap();
    assert_eq!(owned.len(), 1);
    assert_eq!(owned[0].id, "key-fixture");
    assert_eq!(owned[0].role, layer2_core::bots::BotKeyRole::Agent);
    server.abort();
}

#[tokio::test]
async fn active_route_reports_the_first_retained_or_foreign_refusal() {
    use cma_gateway::gateway::nyxid::NyxidClient;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = Arc::new(Mutex::new(Value::Null));
    let server = tokio::spawn({
        let api = api.clone();
        async move {
            let router = Router::new()
                .route(
                    "/api/v1/channel-conversations",
                    get(|State(value): State<Arc<Mutex<Value>>>| async move {
                        Json(value.lock().unwrap().clone())
                    }),
                )
                .with_state(api);
            axum::serve(listener, router).await.unwrap();
        }
    });
    let client = NyxidClient {
        http: reqwest::Client::new(),
        base,
    };
    let mut bot = bot();
    bot.request.external_bot_id = "bot-fixture".into();
    bot.resources.route_id = Some("retained-route".into());
    let held = ["held-key".into()];
    let retained = json!({
        "id":"retained-route", "channel_bot_id":"bot-fixture", "platform":"telegram",
        "agent_api_key_id":"held-key", "platform_conversation_id":"*",
        "default_agent":true, "is_active":true,
    });
    let mut inactive = retained.clone();
    inactive["is_active"] = false.into();
    let mut foreign = retained.clone();
    foreign["id"] = "foreign-route".into();
    for (rows, result) in [
        (vec![], Ok(None)),
        (vec![retained], Ok(Some("held-key".into()))),
        (
            vec![inactive.clone(), foreign.clone()],
            Err(BotError::Unavailable),
        ),
        (vec![foreign, inactive], Err(BotError::Forbidden)),
    ] {
        *api.lock().unwrap() = json!({"total":rows.len(),"conversations":rows});
        assert_eq!(
            client.active_route_key("fixture", &bot, &held).await,
            result
        );
    }
    server.abort();
}

#[tokio::test]
async fn route_creation_refuses_active_same_bot_before_posting() {
    use cma_gateway::gateway::nyxid::NyxidClient;

    struct Provider {
        inventory: Value,
        created: Value,
        posts: Vec<Value>,
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let mut bot = bot();
    bot.request.external_bot_id = "bot-fixture".into();
    let expected_request = json!({
        "channel_bot_id":"bot-fixture", "agent_api_key_id":"requested-key",
        "platform_conversation_id":"*", "default_agent":true,
    });
    let created = json!({
        "id":"new-route", "channel_bot_id":"bot-fixture", "platform":"telegram",
        "agent_api_key_id":"requested-key", "platform_conversation_id":"*",
        "default_agent":true, "is_active":true,
    });
    let mut inactive = created.clone();
    inactive["id"] = "inactive-route".into();
    inactive["is_active"] = false.into();
    let mut unrelated = created.clone();
    unrelated["id"] = "unrelated-route".into();
    unrelated["channel_bot_id"] = "other-bot".into();
    let mut unassigned = created.clone();
    unassigned["id"] = "unassigned-route".into();
    unassigned["channel_bot_id"] = Value::Null;
    let mut existing = created.clone();
    existing["id"] = "existing-route".into();
    existing["platform"] = "other-platform".into();
    let provider = Arc::new(Mutex::new(Provider {
        inventory: json!({
            "total":4, "conversations":[inactive, unrelated, unassigned, existing],
        }),
        created,
        posts: Vec::new(),
    }));
    let app = Router::new()
        .route(
            "/api/v1/channel-conversations",
            get(|State(state): State<Arc<Mutex<Provider>>>| async move {
                Json(state.lock().unwrap().inventory.clone())
            })
            .post(
                |State(state): State<Arc<Mutex<Provider>>>, Json(body): Json<Value>| async move {
                    let mut state = state.lock().unwrap();
                    state.posts.push(body);
                    Json(state.created.clone())
                },
            ),
        )
        .with_state(provider.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = NyxidClient {
        http: reqwest::Client::new(),
        base,
    };
    assert_eq!(
        client
            .create_route("fixture", &bot, "requested-key", None)
            .await,
        Err(BotError::Invalid(
            "the selected external bot already has an active route".into()
        ))
    );
    assert!(provider.lock().unwrap().posts.is_empty());
    provider.lock().unwrap().inventory["conversations"]
        .as_array_mut()
        .unwrap()
        .truncate(3);
    assert_eq!(
        client
            .create_route("fixture", &bot, "requested-key", None)
            .await,
        Err(BotError::Unavailable)
    );
    assert!(provider.lock().unwrap().posts.is_empty());
    provider.lock().unwrap().inventory["total"] = 3.into();
    assert_eq!(
        client
            .create_route("fixture", &bot, "requested-key", None)
            .await,
        Ok("new-route".into())
    );
    assert_eq!(provider.lock().unwrap().posts, [expected_request]);
    server.abort();
}

#[tokio::test]
async fn route_deletion_checks_all_held_rows_before_sending_in_provider_order() {
    use axum::{extract::Path, routing::delete};
    use cma_gateway::gateway::nyxid::NyxidClient;

    #[derive(Default)]
    struct Inventory {
        rows: Vec<Value>,
        deleted: Vec<String>,
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let api = Arc::new(Mutex::new(Inventory::default()));
    let server = tokio::spawn({
        let api = api.clone();
        async move {
            let router = Router::new()
                .route(
                    "/api/v1/channel-conversations",
                    get(|State(api): State<Arc<Mutex<Inventory>>>| async move {
                        let api = api.lock().unwrap();
                        Json(json!({"total":api.rows.len(),"conversations":api.rows}))
                    }),
                )
                .route(
                    "/api/v1/channel-conversations/{route}",
                    delete(|State(api): State<Arc<Mutex<Inventory>>>, Path(id): Path<String>| async move {
                        api.lock().unwrap().deleted.push(id);
                        StatusCode::NO_CONTENT
                    }),
                )
                .with_state(api);
            axum::serve(listener, router).await.unwrap();
        }
    });
    let client = NyxidClient {
        http: reqwest::Client::new(),
        base,
    };
    let mut bot = bot();
    bot.request.external_bot_id = "bot-fixture".into();
    let held = ["held-key".into()];
    let route = |id, provider_bot, key| {
        json!({
            "id":id, "channel_bot_id":provider_bot, "platform":"telegram",
            "agent_api_key_id":key, "platform_conversation_id":"*",
            "default_agent":true, "is_active":false,
        })
    };
    let first = route("z-first", "bot-fixture", "held-key");
    let ignored = route("outside", "other-bot", "other-key");
    let last = route("a-last", "bot-fixture", "held-key");
    let conflicting = route("conflicting", "other-bot", "held-key");
    api.lock().unwrap().rows = vec![first.clone(), ignored.clone(), last.clone(), conflicting];
    assert_eq!(
        client.delete_routes("fixture", &bot, &held, None).await,
        Err(BotError::Invalid(
            "route ownership or routing conflicts with this bot".into()
        ))
    );
    assert!(api.lock().unwrap().deleted.is_empty());
    api.lock().unwrap().rows = vec![first, ignored, last];
    assert_eq!(
        client.delete_routes("fixture", &bot, &held, None).await,
        Ok(())
    );
    assert_eq!(api.lock().unwrap().deleted, ["z-first", "a-last"]);
    server.abort();
}

#[test]
fn provider_key_expiry_rejects_fractional_changes_before_bson_rounding() {
    use cma_gateway::gateway::keys::matches_expiry;

    let requested = "2026-10-23T01:35:42Z";
    assert!(matches_expiry(
        Some("2026-10-23T09:35:42.000000000+08:00"),
        requested
    ));
    assert!(!matches_expiry(
        Some("2026-10-23T01:35:42.000000001Z"),
        requested
    ));
    assert!(!matches_expiry(
        Some("2026-10-23T01:35:42.0000000001Z"),
        requested
    ));
    assert!(!matches_expiry(
        Some("2026-10-23T01:35:42+01:00"),
        requested
    ));
    assert!(!matches_expiry(None, requested));
    assert!(!matches_expiry(Some("not-a-date"), requested));
    assert!(!matches_expiry(Some(requested), "not-a-date"));
    assert!(!matches_expiry(
        Some("2026-01-01T00:00:01Z"),
        "2026-01-01T00:00:00Z"
    ));
}

#[tokio::test]
async fn reconfiguration_requires_new_version_and_exact_readback() {
    use axum::routing::put;

    #[derive(Clone)]
    struct Provider {
        current: Value,
        updates: Arc<Mutex<Value>>,
        requests: Arc<Mutex<Vec<Value>>>,
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let current = json!({
        "channel_id":"channel_fixture","record_id":"record_fixture","version":7,
        "provider":{"slug":"cma_codex","binding_id":"binding_fixture","level":"l2","refused":[]},
        "endpoints":{"nyxid_callback_url":format!("{base}/v1/callbacks/channel_fixture"),
            "custom_event_url":format!("{base}/v1/channels/channel_fixture/events")},
        "definition":{"record_id":"record_fixture","owner":{"kind":"human","subject":"member-id"},
            "profile":{"fixture":"pin"},
            "sources":[{"type":"nyxid_relay","issuer":"https://identity.example","key_id":"route-key",
                "route_ids":["retained-route"],"platform":"telegram","bot_username":"relay-bot"}],
            "secrets":{"agent_key_hash":"sha256:fixture"}}
    });
    let updates = Arc::new(Mutex::new(current.clone()));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let app = Router::new()
        .route(
            "/v1/channel-records/record_fixture",
            get(|State(provider): State<Provider>| async move {
                ([("cmaeg-protocol-version", "1")], Json(provider.current))
            }),
        )
        .route(
            "/v1/channels/channel_fixture",
            put(
                |State(provider): State<Provider>, Json(value): Json<Value>| async move {
                    provider.requests.lock().unwrap().push(value);
                    (
                        [("cmaeg-protocol-version", "1")],
                        Json(provider.updates.lock().unwrap().clone()),
                    )
                },
            ),
        )
        .with_state(Provider {
            current: current.clone(),
            updates: updates.clone(),
            requests: requests.clone(),
        });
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
    let mut bot = bot();
    bot.request.connection_ref = None;
    bot.resources.route_id = Some("retained-route".into());
    bot.resources.credentials.route_key_id = Some("route-key".into());
    bot.resources.credentials.agent_key_hash = Some("fixture".into());
    let observed = client.channel("fixture", &bot).await.unwrap().unwrap();
    assert_eq!(observed.channel.version, 7);
    let mut update = current;
    update["version"] = 8.into();
    for (path, wrong) in [
        ("/version", json!(7)),
        ("/version", json!(6)),
        ("/definition/secrets/agent_key_hash", json!("sha256:other")),
        ("/definition/sources/0/key_id", json!("other")),
        ("/definition/sources/0/route_ids", json!(["other"])),
        (
            "/definition/sources/0/route_ids",
            json!(["retained-route", "other"]),
        ),
    ] {
        let mut changed = update.clone();
        *changed.pointer_mut(path).unwrap() = wrong;
        *updates.lock().unwrap() = changed;
        assert_eq!(
            client
                .configure_with_admission(
                    "fixture",
                    &bot,
                    &observed,
                    &bot.resources.credentials,
                    None,
                    true,
                    None
                )
                .await
                .err(),
            Some(BotError::Unavailable),
            "{path}"
        );
    }
    *updates.lock().unwrap() = update;
    let updated = client
        .configure_with_admission(
            "fixture",
            &bot,
            &observed,
            &bot.resources.credentials,
            None,
            true,
            None,
        )
        .await
        .unwrap();
    assert_eq!(updated.channel.version, 8);
    assert_eq!(updated.route_ids, ["retained-route"]);
    assert_eq!(updated.route_key_id, "route-key");
    assert_eq!(updated.agent_key_hash, "fixture");
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 7);
    for request in requests.iter() {
        assert_eq!(request["expected_version"], 7);
        assert_eq!(
            request["sources"][0]["route_ids"],
            json!(["retained-route"])
        );
    }
    server.abort();
}
