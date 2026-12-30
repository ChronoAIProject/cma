use super::*;
use crate::{
    auth::{attach_subject, persistence::*, AuthMode, AuthState, AUTH_COOKIE_DOMAIN},
    config::GatewayConfig,
    gateway::GatewayBots,
    store::{
        bindings::insert_retained_binding_fixture,
        bots::MongoBotStore,
        bots_mongo_integration_tests::bot,
        sandbox_maintenance::mongo_integration_tests::{active_sandbox, insert_agent, ready_agent},
        sandbox_mongo::MongoSandboxStore,
    },
};
use axum::{
    extract::Form,
    http::HeaderMap,
    middleware::from_fn_with_state,
    routing::{get, post},
    Json,
};
use cma_trigger::guild_shares::{
    launch::{GuildLaunchGrantService, GuildLaunchPolicy},
    GuildShareService, StoredAgents,
};
use layer2_core::{
    account_deletion::AvailableAccounts,
    account_presence::KnownAccounts,
    sandbox::store::SandboxStore,
    Authorization, Capability, SubjectId,
};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::Arc,
    time::{Duration, SystemTime},
};
use uuid::Uuid;

const OWNER: &str = "owner";

pub(super) struct Fixture {
    pub app: Router,
    pub logins: Arc<MemoryAuthStore>,
    pub bots: Arc<dyn BotStore>,
    pub profiles: Arc<layer2_core::profiles::InMemoryProfileStore>,
    pub grants: Arc<super::scope_tests::Grants>,
    pub db: mongodb::Database,
    pub binding: String,
    pub access: String,
    pub browser: String,
    pub renewed: String,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn subject() -> SubjectId {
    SubjectId::new(OWNER)
}

pub(super) fn unique() -> String {
    Uuid::new_v4().simple().to_string()
}

async fn introspect(Form(form): Form<HashMap<String, String>>) -> Json<Value> {
    let permissions = json!(["cma:sandbox:use", "cma:bot:manage"]);
    let Some(kind) = form["token"]
        .strip_prefix("nyx_")
        .and_then(|v| v.split_once('.').map(|(k, _)| k))
    else {
        return Json(json!({"active":true,"sub":OWNER,"permissions":permissions}));
    };
    assert!(form.get("service_id").is_some_and(|v| v == "management"));
    let mut response = json!({
        "active":true, "sub":OWNER, "jti":kind, "token_type":"api_key",
        "scope":"proxy", "aud":"management", "permissions":permissions,
    });
    match kind {
        "wrong-service" => response["aud"] = json!("other"),
        "expired" => response["exp"] = json!(1),
        "no-permission" => response["permissions"] = json!([]),
        "ambiguous" => response["owner_sub"] = json!("different"),
        "foreign" => response["sub"] = json!("other"),
        _ => {}
    }
    Json(response)
}

struct Profiles(Arc<MemoryAuthStore>, Arc<dyn BotInlineProfileResolver>);

#[async_trait::async_trait]
impl BotProfileResolver for Profiles {
    async fn resolve(&self, _: &SubjectId, request: &CreateBot) -> Result<BotProfiles, BotError> {
        let mut profiles = bot(OWNER, "a").profiles;
        let sandbox = &mut profiles.sandbox;
        let reference = request.sandbox_profile.as_ref().unwrap();
        assert_eq!(reference.id, sandbox.profile_id);
        sandbox.revision = reference.revision;
        sandbox.content.service_scopes = match reference.revision {
            1 => vec![layer2_core::ServiceId::new("calendar")],
            2 => vec![layer2_core::ServiceId::new("ornn-api")],
            3 => ["calendar", "files"]
                .map(layer2_core::ServiceId::new)
                .to_vec(),
            _ => return Err(BotError::NotFound),
        };
        sandbox.digest = layer2_core::profiles::content_digest(&sandbox.content).unwrap();
        Ok(profiles)
    }
}

#[async_trait::async_trait]
impl BotInlineProfileResolver for Profiles {
    async fn resolve_inline(
        &self,
        owner: &SubjectId,
        request: &CreateBot,
        credential: Option<&str>,
        key: &str,
        scope: &BotCreationScope,
    ) -> Result<BotProfiles, BotError> {
        let login = self
            .0
            .subject(owner)
            .await
            .unwrap()
            .unwrap()
            .tokens
            .unwrap();
        assert!(
            credential == Some(login.access_token.expose()),
            "expected the current owner sign-in"
        );
        self.1
            .resolve_inline(owner, request, credential, key, scope)
            .await
    }
}

async fn gateway(
    headers: HeaderMap,
    axum::extract::State(store): axum::extract::State<Arc<MemoryAuthStore>>,
) -> impl axum::response::IntoResponse {
    let login = store
        .subject(&subject())
        .await
        .unwrap()
        .unwrap()
        .tokens
        .unwrap();
    assert!(headers["authorization"] == format!("Bearer {}", login.access_token.expose()));
    (
        [("cmaeg-protocol-version", "1")],
        Json(json!({
            "items":[], "accepted_after_ms":3, "first_text":"ok","level":"l2"
        })),
    )
}

impl Fixture {
    pub async fn new() -> Self {
        Self::with_store(None).await
    }

    pub async fn with_store(bots: Option<Arc<dyn BotStore>>) -> Self {
        let client =
            mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
                .await
                .unwrap();
        let db = client.database(&format!("cma_management_{}", unique()));
        crate::store::migrations::prepare_bindings_for_test(&db).await;
        crate::store::prepare_guild_shares_for_test(&db).await;
        crate::store::prepare_guild_launch_for_test(&db).await;
        let store = Arc::new(MongoSandboxStore::open(&client, db.name()).await.unwrap());
        let (binding, _) = insert_retained_binding_fixture(&db).await;
        for (id, agent, key) in [
            ("sbx_first", "agt_first", "first"),
            (binding.sandbox_id.as_str(), "agt_second", "second"),
        ] {
            let mut sandbox = active_sandbox(id);
            sandbox.credential.current.as_mut().unwrap().provider_key_id = key.into();
            sandbox
                .credential
                .queue_revoke(format!("old-{key}"), layer2_core::now_rfc3339());
            store.create_sandbox(sandbox.clone()).await.unwrap();
            insert_agent(
                &store,
                &ready_agent(&sandbox, agent),
                &layer2_core::now_rfc3339(),
            )
            .await;
        }
        let shares = Arc::new(GuildShareService::new(
            Arc::new(store.guild_shares()),
            Arc::new(StoredAgents(store.clone())),
            Arc::new(AvailableAccounts),
            true,
        ));
        let launches = Arc::new(GuildLaunchGrantService::new(
            shares.clone(),
            Arc::new(store.guild_launch_grants()),
            Arc::new(store.guild_launch_uses()),
            Arc::new(AvailableAccounts),
            Arc::new(KnownAccounts::default()),
            GuildLaunchPolicy {
                enabled: true,
                daily_limit: NonZeroU32::new(3),
                total_limit: NonZeroU32::new(10),
            },
        ));
        let logins = Arc::new(MemoryAuthStore::default());
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let discovery = json!({
            "authorization_endpoint":format!("{base}/authorize"),
            "token_endpoint":format!("{base}/token"),
            "userinfo_endpoint":format!("{base}/userinfo"),
            "introspection_endpoint":format!("{base}/introspect"),
        });
        let renewed = unique();
        let renewal = json!({"access_token":renewed, "refresh_token":unique(),"expires_in":3600});
        let grants = Arc::new(super::scope_tests::Grants::default());
        let provider = Router::new()
            .merge(grants.routes())
            .route(
                "/.well-known/openid-configuration",
                get(move || async move { Json(discovery) }),
            )
            .route("/token", post(move || async move { Json(renewal) }))
            .route("/userinfo", get(|| async { Json(json!({"sub":OWNER})) }))
            .route("/introspect", post(introspect))
            .route("/v1/channel-connections", get(gateway))
            .route("/v1/channels/{id}/test", post(gateway))
            .with_state(logins.clone());
        let server = tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
        let auth = AuthState::with_store(
            crate::auth::http_projection::PROJECTION,
            AuthMode::Provider {
                base_url: base.clone(),
                client_id: "fixture".into(),
                client_secret: unique(),
                public_url: "https://example.test".into(),
            },
            None,
            logins.clone(),
        )
        .with_agent_key_service(Some("management".into()))
        .with_binding_store(store.clone());
        let gateway = GatewayBots::new(
            &GatewayConfig {
                base_url: base.clone(),
                public_url: base.clone(),
                public_api_url: base.clone(),
                public_api_aliases: vec![],
                binding_preparation_enabled: false,
                conversation_reset_enabled: false,
            },
            auth.clone(),
            &base,
            "fixture",
        )
        .unwrap();
        let bots = match bots {
            Some(store) => store,
            None => Arc::new(MongoBotStore::open(&client, db.name()).await.unwrap()),
        };
        let records = Arc::new(layer2_core::profiles::InMemoryProfileStore::default());
        let profiles = Arc::new(Profiles(
            logins.clone(),
            crate::composition::inline_bot_profiles(records.clone()),
        ));
        let service = BotService::new(bots.clone(), profiles.clone(), "registered".into())
            .with_creation_scope(
                auth.clone(),
                crate::config::REQUIRED_BASELINE_SERVICES
                    .iter()
                    .copied()
                    .map(layer2_core::ServiceId::new)
                    .collect(),
            )
            .with_inline_profiles(profiles)
            .with_bindings(store);
        let app = layer1_public::rest::guild_shares_router(shares, launches)
            .merge(layer1_public::rest::bot_router(BotControl::new(
                service, gateway,
            )))
            .route_layer(from_fn_with_state(auth, attach_subject));
        Self {
            app,
            db,
            logins,
            bots,
            profiles: records,
            grants,
            binding: binding.binding_id,
            access: unique(),
            browser: unique(),
            renewed,
            server,
        }
    }

    pub async fn sign_in(&self, owner: &str, renewable: bool, seconds: u64) {
        let subject = SubjectId::new(owner);
        let now = SystemTime::now();
        self.logins
            .put_subject(SubjectAuthState::new(
                subject.clone(),
                Authorization::new([Capability::UseOwnSandboxes, Capability::ManageOwnBots]),
                Default::default(),
                Some(DurableSubjectTokens {
                    access_token: SecretValue::new(self.access.clone()),
                    refresh_token: renewable.then(|| SecretValue::new(unique())),
                    expires_at: now + Duration::from_secs(seconds),
                }),
            ))
            .await
            .unwrap();
        self.logins
            .put_browser_login(BrowserLogin {
                id: SecretDigest::identify(AUTH_COOKIE_DOMAIN, &self.browser),
                subject,
                expires_at: now + Duration::from_secs(7200),
            })
            .await
            .unwrap();
    }

    pub async fn bound_bot(&self, state: BotState) -> String {
        let mut row = bot(OWNER, "a");
        row.creation_key_hash = unique().repeat(2);
        self.bind(&mut row, state);
        self.bots.insert(&row).await.unwrap();
        row.bot_id
    }

    pub fn bind(&self, bot: &mut Bot, state: BotState) {
        bot.state = state;
        bot.work = None;
        bot.resources.channel = Some(BotChannel {
            channel_id: "test".into(),
            record_id: bot.record_id.clone(),
            version: 1,
            binding_id: self.binding.clone(),
            level: "l2".into(),
            callback_url: String::new(),
            event_url: String::new(),
        });
    }
}
