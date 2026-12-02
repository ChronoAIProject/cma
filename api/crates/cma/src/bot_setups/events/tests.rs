//! Real gateway attestation, CMA advance router and durable stores. Only identity
//! login and downstream provisioning ports are fixtures; context is never stubbed.
use super::*;

#[path = "gateway_test_fixture.rs"]
mod gateway_test_fixture;
use crate::store::{
    bot_setup_contexts::MongoBotSetupContextStore, bot_setups::MongoBotSetupStore,
    AuthEncryptionKey,
};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Extension, Json, Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use cmaeg::{
    channels::resolver::ChannelResolver,
    http::readiness::Readiness,
    providers::{ProviderClient, ProviderRegistry},
    records::RecordClient,
    tools::ToolsState,
    turns::TurnTracker,
    ChannelCacheConfig,
};
use cmaeg_core::{
    activity::Activity,
    channel::ChannelDefinition,
    ids::ConversationId,
    seal::{
        event_ref::activity_digest, seal_blob, ChannelPointer, EventRef, EventRefPayload,
        MasterKeyRing, ReplyAddress,
    },
};
use gateway_test_fixture::*;
use layer2_core::resource_access::ResourceOwner;
use mongodb::Client;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::task::JoinHandle;

const BINDING: &str = "bnd_fatherfixture";
const KEY: &str = "nyxid_ag_father_fixture_1234567890";

struct Dependencies {
    http: reqwest::Client,
    gateway: String,
    contexts: Arc<MongoBotSetupContextStore>,
}
#[async_trait::async_trait]
impl BotSetupDependencies for Dependencies {
    async fn event(
        &self,
        binding: &str,
        credential: &str,
        reference: &str,
        activity: Option<&Value>,
    ) -> Result<SetupEvent, BotError> {
        EventVerifier {
            http: &self.http,
            gateway: &self.gateway,
            binding: BINDING,
            contexts: self.contexts.as_ref(),
        }
        .verify(binding, credential, reference, activity)
        .await
    }
    async fn identity(&self, actor: &ExternalActor) -> Result<SetupIdentity, BotError> {
        assert_eq!(actor.actor_id, "user-1");
        Ok(SetupIdentity {
            login_url: Some("https://identity.example/login".into()),
            ..Default::default()
        })
    }
    async fn confirm_identity(
        &self,
        _: &ExternalActor,
        _: &str,
    ) -> Result<SetupIdentity, BotError> {
        panic!("fresh event must request login")
    }
    async fn owners(&self, _: &ExternalActor, _: &str) -> Result<Vec<SetupOwnerChoice>, BotError> {
        panic!("not linked")
    }
    async fn defaults(&self) -> Result<SetupConfiguration, BotError> {
        Ok(serde_json::from_value(json!({
            "agent":{"model":"fixture","thinking_effort":"medium","permission_level":"guarded","skills":[],"system_prompt":""},
            "workspace":{"location":{"type":"directory","name":"work"},"name":"work","setup_commands":[],"agent_profiles":[]},
            "sandbox":{"cpu_millis":1000,"memory_mib":2048,"nyxid_services":[],"agent_provider":"codex","model_access":"chronoai_managed","max_workspaces":1,"max_agents_per_workspace":1,"workspace_profiles":[],"software_install_commands":[],"environment_variables":[]},
            "availability":{"warmup_enabled":false,"warmup_count":1,"always_keep_alive":false}
        })).unwrap())
    }
    async fn validate_configuration(&self, _: &SetupConfiguration) -> Result<(), BotError> {
        Ok(())
    }
    async fn services(
        &self,
        _: &ExternalActor,
        _: &str,
        _: &ResourceOwner,
    ) -> Result<Vec<SetupServiceChoice>, BotError> {
        panic!("not linked")
    }
    async fn connect(
        &self,
        _: &ExternalActor,
        _: &str,
        _: &ResourceOwner,
        _: &str,
    ) -> Result<String, BotError> {
        panic!("not linked")
    }
    async fn external_bots(
        &self,
        _: &ExternalActor,
        _: &str,
        _: &ResourceOwner,
    ) -> Result<Vec<SetupExternalBot>, BotError> {
        panic!("not linked")
    }
    async fn connection_authority_stamp(&self, _: &BotSetup) -> Result<String, BotError> {
        unreachable!("fixture does not request channel connections")
    }
    async fn channel_connection(&self, _: &BotSetup) -> Result<SetupConnectionStatus, BotError> {
        unreachable!("fixture does not request channel connections")
    }
    async fn cancel_channel_connection(&self, _: &BotSetup) -> Result<(), BotError> {
        unreachable!("fixture does not request channel connections")
    }
    async fn provision(&self, _: &BotSetup) -> Result<SetupResult, BotError> {
        panic!("not linked")
    }
    async fn result(&self, _: &BotSetup) -> Result<SetupResult, BotError> {
        panic!("not provisioned")
    }
}

fn advance_router(
    store: Arc<MongoBotSetupStore>,
    contexts: Arc<MongoBotSetupContextStore>,
    gateway: &str,
) -> Router {
    let service = BotSetupService::new(
        store,
        Arc::new(Dependencies {
            http: reqwest::Client::new(),
            gateway: gateway.into(),
            contexts,
        }),
    );
    layer1_public::rest::bot_setup_router(service)
        .layer(Extension(layer1_public::AuthMethod::BindingKey {
            binding_id: BINDING.into(),
        }))
        .layer(Extension(layer1_public::DelegatedCredential::new(
            KEY.into(),
        )))
}

#[path = "retained_event_tests.rs"]
mod retained_event;

#[test]
fn verified_input_preserves_user_words_for_agent_action_consent() {
    for text in [
        "/setup",
        "/setup create",
        "create",
        "Create Bot",
        "  hi  ",
        "/start link_abc-123",
        "link_abc-123",
        "make a paper assistant",
        "{\"agent\":{}}",
    ] {
        let kind = json!({"type":"message", "text":text});
        let input = setup_input(&kind).unwrap();
        assert!(matches!(input, SetupInput::Text(ref value) if value == text));
        assert_eq!(kind["text"], text);
    }
    for (name, args, expected) in [
        ("setup", "create", "/setup create"),
        ("start", "link_abc-123", "/start link_abc-123"),
        ("create", "", "/create"),
    ] {
        let input = setup_input(&json!({"type":"command", "name":name, "args":args})).unwrap();
        assert!(matches!(input, SetupInput::Text(ref value) if value == expected));
    }
}

#[test]
fn connection_completion_is_a_notification_without_human_consent() {
    let mut activity = json!({"actor":{"kind":"system","id":"original-sender"},
        "kind":{"type":"event","ce":{"type":"gateway.connection.ready","data":{"connection_ref":"opaque","status":"ready"}}}});
    assert!(is_connection_notification(&activity));
    assert!(matches!(
        setup_input(&activity["kind"]).unwrap(),
        SetupInput::Notification
    ));
    activity["kind"]["ce"]["type"] = "arbitrary.event".into();
    assert!(!is_connection_notification(&activity));
    activity["kind"] = json!({"type":"message","text":"Create Bot"});
    assert!(!is_connection_notification(&activity));
}
