use super::tests::{owner, Fixture};
use axum::{extract::State, http::StatusCode};
use serde_json::{json, Value};

#[tokio::test]
async fn runtime_policy_keeps_outbound_capability_in_sync_with_admission() {
    use crate::providers::{ProviderClient, ProviderRegistry};
    use cma_runtime_policy::{
        RegistryV1, Revision, RuntimeSwitchKey, Scope, SnapshotCell, SnapshotVersion,
        ValidatedSnapshot,
    };
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    let fixture = Fixture::new().await;
    let mut service = fixture.service();
    let scope = Scope::EventGateway;
    let policy = Arc::new(SnapshotCell::platform(scope));
    service.management.providers = Arc::new(
        ProviderClient::new(
            ProviderRegistry::parse("[]").unwrap(),
            Duration::from_secs(1),
            Duration::from_secs(1),
            2,
        )
        .unwrap()
        .with_runtime_policy(policy.clone()),
    );
    let epoch = uuid::Uuid::new_v4();
    for (revision, enabled, age, expected) in [
        (0, true, 0, false),
        (1, false, 0, false),
        (2, true, 0, true),
        (3, true, 31, false),
        (4, false, 0, false),
    ] {
        if revision != 0 {
            let mut values = RegistryV1::defaults(scope);
            values.insert(RuntimeSwitchKey::OutboundMessages, enabled);
            let snapshot = ValidatedSnapshot::from_effective(
                SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
                scope,
                values,
            )
            .unwrap();
            policy
                .install(snapshot, Instant::now(), Duration::from_secs(age))
                .unwrap();
        }
        let response =
            crate::http::connections::capabilities(State(service.clone()), owner("alice", false))
                .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            body["relay_authoring"]["outbound_messages_writes_enabled"],
            expected,
        );
        assert_eq!(service.management.outbound_admission().is_ok(), expected);
    }
}

#[tokio::test]
async fn custom_authoring_discovery_reports_gate_and_provider_recovery_independently() {
    use crate::providers::{ProviderClient, ProviderRegistry};
    use std::{sync::Arc, time::Duration};

    let fixture = Fixture::new().await;
    for enabled in [false, true] {
        for recovery in [false, true] {
            let mut service = fixture.service();
            service.management.custom_durable_execution_enabled = enabled;
            let mut provider = json!({
                "slug":"cma_codex", "base_url":"https://provider.example", "kind":"responses_http",
                "paths":{
                    "agent_card":"/.well-known/agent-card.json",
                    "binding":"/api/v1/cmaeg/bindings/{binding_id}",
                    "conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}",
                    "responses":"/api/v2/responses"
                },
                "max_inflight":8
            });
            if recovery {
                provider["paths"]["recovery"] = json!({
                    "response":"/api/v2/responses/{response_id}",
                    "events":"/api/v2/responses/{response_id}/events"
                });
            }
            service.management.providers = Arc::new(
                ProviderClient::new(
                    ProviderRegistry::parse(&json!([provider]).to_string()).unwrap(),
                    Duration::from_secs(1),
                    Duration::from_secs(2),
                    8,
                )
                .unwrap(),
            );
            let response =
                crate::http::connections::capabilities(State(service), owner("alice", false)).await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(response.headers()["cache-control"], "no-store");
            let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
                .await
                .unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                value["relay_authoring"]["custom_durable_execution_enabled"],
                enabled
            );
            assert_eq!(
                value["relay_authoring"]["response_recovery_providers"],
                if recovery {
                    json!(["cma_codex"])
                } else {
                    json!([])
                }
            );
        }
    }
}

#[tokio::test]
async fn relay_authoring_reports_writer_gates_without_expanding_native_connections() {
    let fixture = Fixture::new().await;
    for enabled in [false, true] {
        let mut service = fixture.service();
        service.management.native_lark_admission_enabled = enabled;
        service.management.native_discord_thread_history_enabled = enabled;
        service.management.native_discord_thread_lifecycle_enabled = enabled;
        service
            .management
            .native_discord_conversation_history_enabled = enabled;
        service.management.native_discord_reactions_enabled = enabled;
        service.management.native_discord = if enabled {
            crate::discord::selection::Selection::discovering(Default::default())
        } else {
            Default::default()
        };
        service.management.outbound_messages_writes_enabled = !enabled;
        service.management.outbound_relay = Some(
            crate::delivery::relay_client::RelayClient::new(
                "https://relay.example",
                std::time::Duration::from_secs(1),
            )
            .unwrap()
            .with_native_media(enabled),
        );
        let response =
            crate::http::connections::capabilities(State(service), owner("alice", false)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["platforms"].as_array().unwrap().len(), 1);
        assert_eq!(value["platforms"][0]["id"], "telegram");
        let relay = &value["relay_authoring"];
        assert_eq!(relay["dynamic_sources_writes_enabled"], true);
        assert_eq!(relay["relay_raw_verification_writes_enabled"], true);
        assert_eq!(relay["lark_resource_writes_enabled"], true);
        assert_eq!(relay["lark_message_effects_writes_enabled"], true);
        assert_eq!(relay["native_lark_writes_enabled"], enabled);
        assert_eq!(relay["native_lark_intake_enabled"], enabled);
        assert_eq!(relay["native_lark_controls_enabled"], enabled);
        assert_eq!(relay["native_lark_forms_enabled"], enabled);
        assert_eq!(relay["native_discord_thread_history_enabled"], enabled);
        assert_eq!(relay["native_discord_thread_lifecycle_enabled"], enabled);
        assert_eq!(
            relay["native_discord_conversation_history_enabled"],
            enabled
        );
        assert_eq!(relay["native_lark_conversation_history_enabled"], true);
        assert_eq!(relay["native_discord_reactions_enabled"], enabled);
        assert_eq!(relay["native_discord_rich_content_enabled"], enabled);
        assert_eq!(relay["native_discord_forwards_enabled"], enabled);
        assert_eq!(relay["multi_consumer_writes_enabled"], true);
        assert_eq!(relay["native_bot_mentions_writes_enabled"], true);
        assert_eq!(relay["thread_contract_writes_enabled"], true);
        assert_eq!(relay["outbound_messages_writes_enabled"], !enabled);
        assert_eq!(relay["native_media_writes_enabled"], enabled);
        let platforms = relay["platforms"].as_array().unwrap();
        assert_eq!(platforms.len(), 6);
        for platform in platforms {
            let expected = match platform["id"].as_str().unwrap() {
                "discord" | "whatsapp" => json!([
                    {"id":"raw_event", "writes_enabled":true},
                    {"id":"trusted_normalized", "writes_enabled":true}
                ]),
                "slack" => json!([{"id":"trusted_normalized", "writes_enabled":true}]),
                _ => json!([{"id":"native_event", "writes_enabled":true}]),
            };
            assert_eq!(platform["verification_modes"], expected);
        }
    }
}

#[tokio::test]
async fn native_whatsapp_capabilities_reflect_admission_and_flow_storage() {
    let fixture = Fixture::new().await;
    for bits in 0..8 {
        let mut service = fixture.service();
        service.management.native_whatsapp_forms_enabled = bits & 4 != 0;
        service.management.whatsapp_flows_readiness = if bits & 1 != 0 {
            crate::records::WhatsappFlowsReadiness::Ready
        } else {
            crate::records::WhatsappFlowsReadiness::Unprovisioned
        };
        service.management.native_whatsapp_admission_enabled = bits & 2 != 0;
        let response =
            crate::http::connections::capabilities(State(service), owner("alice", false)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        let authoring = &value["relay_authoring"];
        for name in [
            "native_whatsapp_writes_enabled",
            "native_whatsapp_groups_writes_enabled",
            "native_whatsapp_message_events_enabled",
        ] {
            assert_eq!(authoring[name], bits & 2 != 0, "{name}");
        }
        assert_eq!(
            authoring["native_whatsapp_flow_writes_enabled"],
            bits & 3 == 3
        );
        assert_eq!(authoring["native_whatsapp_forms_enabled"], bits == 7);
        assert_eq!(
            authoring["native_whatsapp_auto_activation_enabled"],
            bits & 2 != 0
        );
        assert_eq!(value["platforms"][0]["id"], "telegram");
    }
    let mut unavailable = fixture.service();
    unavailable.management.native_whatsapp_forms_enabled = true;
    unavailable.management.native_whatsapp_admission_enabled = true;
    unavailable.management.whatsapp_flows_readiness =
        crate::records::WhatsappFlowsReadiness::Unavailable;
    let response =
        crate::http::connections::capabilities(State(unavailable), owner("alice", false)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let value: Value = serde_json::from_slice(
        &axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        value["relay_authoring"]["native_whatsapp_flow_writes_enabled"],
        false
    );
    assert_eq!(
        value["relay_authoring"]["native_whatsapp_forms_enabled"],
        false
    );
}

#[tokio::test]
async fn missing_relay_does_not_advertise_native_media() {
    let fixture = Fixture::new().await;
    let mut service = fixture.service();
    service.management.outbound_messages_writes_enabled = true;
    let response =
        crate::http::connections::capabilities(State(service), owner("alice", false)).await;
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
        .await
        .unwrap();
    let value: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        value["relay_authoring"]["native_media_writes_enabled"],
        false
    );
}

#[tokio::test]
async fn capability_and_owned_connection_discovery_require_authentication() {
    let fixture = Fixture::new().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let service = fixture.service();
    let server = tokio::spawn(async move {
        axum::serve(listener, crate::http::connections::router(service))
            .await
            .unwrap();
    });
    for path in ["/v1/channel-capabilities", "/v1/channel-connections"] {
        let response = reqwest::get(format!("http://{address}{path}"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
    server.abort();
}

#[tokio::test]
async fn telegram_topic_capabilities_require_durable_admission_and_persistent_fences() {
    let fixture = Fixture::new().await;
    for (durable, topics_ready) in [(false, false), (true, false), (true, true)] {
        let mut service = fixture.service();
        service.management.native_telegram_topics_ready = topics_ready;
        service.management.native_telegram_durable_admission_enabled = durable;
        let response =
            crate::http::connections::capabilities(State(service), owner("alice", false)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        for capability in [
            "native_telegram_general_topic_lifecycle_enabled",
            "native_telegram_topic_lifecycle_enabled",
            "native_telegram_topic_creation_enabled",
        ] {
            assert_eq!(value["relay_authoring"][capability], topics_ready);
        }
        assert_eq!(
            value["relay_authoring"]["native_telegram_message_events_enabled"],
            durable
        );
    }
}
