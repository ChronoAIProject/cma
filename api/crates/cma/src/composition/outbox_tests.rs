//! The production Outbox composition settles every effect family from MongoDB.
//!
//! The worker, its shard routing, debt rows, Home fence, cleanup checkpoints,
//! Bot routes and connection custody are the production code paths. The NyxID,
//! Event Gateway and Kubernetes peers are local HTTP fixtures.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use layer2_core::{
    bots::{Bot, BotChannel, BotError, BotState},
    CompensationDebtKind, SandboxId, SubjectId,
};
use layer3_adapter::{
    agent_sandbox::{
        AgentSandboxClient, AgentSandboxConfig, NativeHomeVolumes, NativePoolBinding,
        NativePoolClaim, NativePoolClaimRequest, NativePoolControl, NativePoolHomeOrigin,
        NativePoolSpec,
    },
    HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest, HomeVolumeStore,
};
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, WriteConcern},
    Client, Collection, Database,
};
use serde_json::json;

use super::*;
use crate::{
    agent_manager::relay::WorkKind,
    auth::persistence::SecretValue,
    outbox::{authority::ChannelGrants, credential::CredentialSettlement, worker::OutboxWorker},
    shutdown::ShutdownCoordinator,
    store::outbox_debts::{
        CredentialTarget, DebtResource, DebtWriter, HomeTarget, InsertOutcome, Origin,
        PendingIntent, UnbindTarget,
    },
    worker_supervision::Workers,
};

pub(super) const OWNER: &str = "fixture-owner";
pub(super) const GRANT: &str = "synthetic-owner-grant";
const NAMESPACE: &str = "fixture";
const ALLOCATION: &str = "original-member";
const MINT_DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

pub(super) struct Grants;

#[async_trait::async_trait]
impl crate::sandbox::OwnerTokenSource for Grants {
    async fn token_for(&self, owner: &SubjectId) -> Result<Option<SecretValue>, String> {
        assert_eq!(owner.as_str(), OWNER);
        Ok(Some(SecretValue::new(GRANT.into())))
    }
}

#[async_trait::async_trait]
impl ChannelGrants for Grants {
    async fn route_grant(&self, bot: &Bot) -> Result<SecretValue, BotError> {
        assert_eq!(bot.owner.as_str(), OWNER);
        Ok(SecretValue::new(GRANT.into()))
    }
}

/// One HTTP peer serves the NyxID receipt, Event Gateway deletes and a
/// Kubernetes API in which every original allocation is already absent.
#[derive(Default)]
struct Peer {
    calls: Mutex<Vec<(Method, String, Option<String>)>>,
}

impl Peer {
    fn calls(&self) -> Vec<(Method, String)> {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .map(|(method, uri, _)| (method.clone(), uri.clone()))
            .collect()
    }

    fn deletes(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|(method, uri)| *method == Method::DELETE && uri.starts_with("/v1/"))
            .map(|(_, uri)| uri)
            .collect()
    }
}

async fn respond(State(peer): State<Arc<Peer>>, request: Request) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    let bearer = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    peer.calls
        .lock()
        .unwrap()
        .push((method.clone(), uri.to_string(), bearer.clone()));
    let path = uri.path();
    if let Some(rest) = path.strip_prefix("/api/v1/api-key-issuances/") {
        assert_eq!(method, Method::GET);
        assert_eq!(bearer.as_deref(), Some(&*format!("Bearer {GRANT}")));
        let operation = rest.strip_suffix("/retirement").unwrap();
        let digest = uri
            .query()
            .and_then(|query| query.strip_prefix("request_sha256="))
            .unwrap();
        return Json(json!({
            "operation_id": operation, "owner": OWNER, "request_sha256": digest,
            "receipt_id": "fixture-receipt", "revision": 1, "state": "revoked",
            "key_id": "fixture-issued-key",
        }))
        .into_response();
    }
    if path.starts_with("/v1/channels/") || path.starts_with("/v1/channel-connections/") {
        assert_eq!(method, Method::DELETE);
        assert_eq!(bearer.as_deref(), Some(&*format!("Bearer {GRANT}")));
        return (
            StatusCode::NO_CONTENT,
            [("cmaeg-protocol-version", "1")],
            "",
        )
            .into_response();
    }
    let resource = path.rsplit('/').next().unwrap_or_default();
    let (api, kind) = match resource {
        "pods" => {
            let query = uri.query().unwrap_or_default();
            assert!(query.contains("watch=true") && query.contains("sendInitialEvents=true"));
            let end = json!({"type":"BOOKMARK","object":{"apiVersion":"v1","kind":"Pod",
                "metadata":{"resourceVersion":"9","annotations":{"k8s.io/initial-events-end":"true"}}}});
            return format!("{end}\n").into_response();
        }
        "sandboxes" => ("agents.x-k8s.io/v1beta1", "SandboxList"),
        "persistentvolumeclaims" => ("v1", "PersistentVolumeClaimList"),
        _ => {
            return (
                StatusCode::NOT_FOUND,
                Json(json!({"apiVersion":"v1","kind":"Status","status":"Failure",
                    "reason":"NotFound","message":"NotFound","code":404})),
            )
                .into_response()
        }
    };
    Json(json!({
        "apiVersion": api, "kind": kind,
        "metadata": {"resourceVersion": "9", "continue": ""}, "items": [],
    }))
    .into_response()
}

async fn serve(peer: Arc<Peer>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().fallback(respond).with_state(peer);
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (base, task)
}

/// The native provider's home store and pool control over the fixture API.
pub(super) struct NativeHomes {
    pools: AgentSandboxClient,
    storage: NativeHomeVolumes,
}

impl NativeHomes {
    pub(super) fn new(base: &str) -> Self {
        let wire = kube::Client::try_from(kube::Config::new(base.parse().unwrap())).unwrap();
        let config = AgentSandboxConfig {
            namespace: NAMESPACE.into(),
            deployment: "fixture-controller".into(),
            runtime_class: None,
            service_account: "fixture-service".into(),
            image_pull_secrets: Vec::new(),
            template_network_policy: None,
            template_fs_group_change_policy: None,
            native_claim_guard_enabled: false,
            native_resume_placement_enabled: false,
            runtime_startup_breaker_enabled: false,
            control_key: "fixture".repeat(8),
        };
        Self {
            pools: AgentSandboxClient::new(wire.clone(), config.clone(), "fixture").unwrap(),
            storage: NativeHomeVolumes::new(wire, config, "fixture").unwrap(),
        }
    }

    /// The exact confirmed home a native allocation recorded for this Sandbox.
    fn confirmed_home(&self, sandbox: &str) -> HomeTarget {
        self.home_with_mode(sandbox, HomeVolumeMode::NativeVctEmptyV1)
    }

    fn home_with_mode(&self, sandbox: &str, mode: HomeVolumeMode) -> HomeTarget {
        let uid = sandbox.replace('_', "-");
        let home = HomeVolumeRequest {
            volume_id: format!("{sandbox}-volume"),
            sandbox_id: sandbox.into(),
            scope: self.storage.allocation_scope(),
            policy: HomeVolumePolicy {
                mode,
                storage_class: "fixture-class".into(),
                capacity_gib: 64,
                template_name: String::new(),
                template_generation: String::new(),
            },
        };
        let plan = self
            .pools
            .warm_pools()
            .plan(&NativePoolSpec {
                cold_canary: false,
                generation: 0,
                image: layer3_adapter::released_image(format!(
                    "fixture.invalid/runtime@sha256:{}",
                    "a".repeat(64)
                )),
                cpu_millis: 1000,
                memory_mib: 1024,
                home: home.policy.clone(),
            })
            .unwrap();
        let request = NativePoolClaimRequest {
            home: home.clone(),
            pool: NativePoolBinding {
                name: format!("cma-pool-{}", &plan.config_sha256[..48]),
                uid: "original-pool".into(),
                template_name: format!("cma-template-{}", &plan.config_sha256[..48]),
                template_uid: "original-template".into(),
                spec: plan.spec,
                pod_policy: plan.pod_policy,
                config_sha256: plan.config_sha256,
            },
            runtime_generation: 1,
        };
        let suffix = layer3_adapter::provider_request_digest(&(
            "fixture-controller",
            &home.sandbox_id,
            request.runtime_generation,
        ))
        .unwrap();
        let claim = NativePoolClaim {
            request,
            name: format!("cma-claim-{}", &suffix[..48]),
            uid: format!("{uid}-claim"),
            resource_version: "1".into(),
            sandbox_name: Some(ALLOCATION.into()),
        };
        HomeTarget {
            allocation_id: ALLOCATION.into(),
            allocation_uid: format!("{uid}-allocation"),
            receipt: Some(HomeVolumeReceipt {
                volume_id: home.volume_id.clone(),
                request_sha256: home.computed_sha256(),
                storage_reference: format!("home-{ALLOCATION}"),
                storage_generation: format!("{uid}-pvc"),
                native_authority: Some(Box::new(NativePoolHomeOrigin {
                    claim,
                    sandbox_uid: format!("{uid}-allocation"),
                    pvc_uid: format!("{uid}-pvc"),
                })),
            }),
            home,
        }
    }
}

pub(crate) async fn absent_native_allocation(
    sandbox: &str,
) -> (
    Arc<dyn layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes>>,
    HomeTarget,
    tokio::task::JoinHandle<()>,
) {
    let (base, server) = serve(Arc::new(Peer::default())).await;
    let adapter = Arc::new(NativeHomes::new(&base));
    let mut home = adapter.home_with_mode(sandbox, HomeVolumeMode::NativeVctFullHomeV2);
    let claim = &mut home
        .receipt
        .as_mut()
        .unwrap()
        .native_authority
        .as_mut()
        .unwrap()
        .claim;
    claim.name = format!(
        "cma-claim-{}",
        layer2_core::DeterministicKeyTree::pool_claim_name(
            "fixture-controller",
            sandbox,
            claim.request.runtime_generation,
        )
    );
    (adapter, home, server)
}

#[async_trait::async_trait]
impl layer3_adapter::SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for NativeHomes {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        panic!("Outbox release never reads runtime capabilities")
    }

    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
        panic!("Outbox release never provisions")
    }

    async fn reconnect_agent(
        &self,
        _: &layer3_adapter::RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("Outbox release never reconnects an Agent")
    }

    async fn resources(
        &self,
        _: &layer3_adapter::RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("Outbox release never reads resources")
    }

    async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Outbox release never tears down a runtime handle")
    }

    fn home_volumes(&self) -> Option<&dyn HomeVolumeStore> {
        Some(&self.storage)
    }

    fn native_pools_for_home(
        &self,
        _: &HomeVolumeRequest,
    ) -> layer3_adapter::Result<Option<&dyn NativePoolControl>> {
        Ok(Some(self.pools.warm_pools()))
    }
}

fn origin(sandbox: &str) -> Origin {
    Origin {
        resource: DebtResource::Sandbox(SandboxId(sandbox.into())),
        sandbox_id: SandboxId(sandbox.into()),
        owner_id: SubjectId::new(OWNER),
        op_id: format!("{sandbox}-retire"),
        op_fence: 4,
        write_fence: 4,
    }
}

async fn retiring_parent(db: &Database, origin: &Origin) {
    db.collection::<Document>("sandboxes")
        .insert_one(doc! {
            "_id": origin.sandbox_id.as_str(), "status": "retiring", "owner": OWNER,
            "name": origin.sandbox_id.as_str(),
            "op_lease": {
                "op_id": &origin.op_id, "op_fence": origin.write_fence as i64,
                "op_kind": "retire_sandbox", "phase": "executing",
            },
            "revision": 1_i64, "owner_slot_released": true,
            "owner_slot_release_origin": {"op_id": &origin.op_id, "op_fence": origin.op_fence as i64},
        })
        .await
        .unwrap();
}

/// Publish debt through the production writer under the parent's retire lease.
async fn publish(
    client: &Client,
    store: &crate::store::MongoSandboxStore,
    origin: &Origin,
    intents: Vec<PendingIntent>,
) {
    let writer = store.outbox_debts();
    let mut session = client.start_session().await.unwrap();
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let outcomes = writer
        .upsert_pending(&mut session, origin, &intents, now)
        .await
        .unwrap();
    assert!(outcomes
        .iter()
        .all(|outcome| *outcome == InsertOutcome::Inserted));
    session.commit_transaction().await.unwrap();
}

/// A Bot whose stored route binds `channel` through `connection`.
fn bot(id: &str, binding: &str, channel: &str, connection: &str) -> Bot {
    use layer2_core::profiles::content_digest;
    // The same valid record shape as `store::bots_mongo_integration_tests::bot`.
    let agent = json!({"model":"test","thinking_effort":"medium","permission_level":"guarded",
        "skills":[],"system_prompt":""});
    let sandbox = json!({"cpu_millis":1000,"memory_mib":2048,"nyxid_services":[],
        "agent_provider":"codex","model_access":"chronoai_managed","max_workspaces":1,
        "max_agents_per_workspace":1,"workspace_profiles":[],"software_install_commands":[],
        "environment_variables":[]});
    let workspace = json!({"location":{"type":"directory","name":"project"},"name":"project",
        "setup_commands":[],"agent_profiles":[]});
    let at = layer2_core::now_rfc3339();
    let mut bot: Bot = serde_json::from_value(json!({
        "bot_id": id, "owner": OWNER,
        "request": {
            "name": "test", "connection_ref": connection,
            "profile": {"id": "agp_test", "revision": 1},
            "admission": {"type": "all"},
            "reply": {"auto_final": true, "ack_after_ms": 2000},
        },
        "profiles": {
            "resolved_model": "test",
            "agent": {"profile_id":"agp_test","revision":1,"digest":content_digest(&agent).unwrap(),
                "content":agent,"published_at":at},
            "sandbox": {"profile_id":"sbp_test","revision":1,"digest":content_digest(&sandbox).unwrap(),
                "content":sandbox,"published_at":at},
            "workspace": {"profile_id":"wkp_test","revision":1,"digest":content_digest(&workspace).unwrap(),
                "content":workspace,"published_at":at},
        },
        "provider": "registered", "record_id": format!("record-{id}"),
        "resources": {"channel": null, "route_id": null, "credentials": {}, "replacement": null},
        "state": "active", "work": null, "generation": 1, "revision": 1,
        "creation_key_hash": format!("{id:0>64}"), "request_fingerprint": "b".repeat(64),
        "created_at": at, "updated_at": at, "last_test": null,
    }))
    .unwrap();
    bot.resources.channel = Some(BotChannel {
        channel_id: channel.into(),
        record_id: format!("record-{channel}"),
        version: 7,
        binding_id: binding.into(),
        level: "fixture".into(),
        callback_url: "https://gateway.invalid/callback".into(),
        event_url: "https://gateway.invalid/event".into(),
    });
    bot.state = BotState::Active;
    bot
}

async fn put_bot(db: &Database, bot: &Bot) {
    db.collection::<Document>("bots")
        .insert_one(doc! {
            "_id": &bot.bot_id, "document_schema_version": 1, "owner": bot.owner.as_str(),
            "creation_key_hash": &bot.creation_key_hash, "revision": bot.revision as i64,
            "runnable": true, "deleted": false,
            "bot": mongodb::bson::serialize_to_bson(bot).unwrap(),
        })
        .await
        .unwrap();
}

fn unbind(binding: &str, channel: &str, connection: &str) -> UnbindTarget {
    UnbindTarget {
        channel_id: channel.into(),
        connection_ref: connection.into(),
        binding_id: binding.into(),
        version: 7,
    }
}

pub(super) async fn await_rows(
    rows: &Collection<Document>,
    keys: &[String],
    status: &str,
) -> Vec<Document> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let found: Vec<Document> = futures_util::TryStreamExt::try_collect(
                rows.find(doc! {"_id": {"$in": keys.to_vec()}, "status": status})
                    .await
                    .unwrap(),
            )
            .await
            .unwrap();
            if found.len() == keys.len() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("debts {keys:?} did not reach {status}"))
}

async fn await_error(rows: &Collection<Document>, key: &str, error: &str) -> Document {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Some(row) = rows
                .find_one(doc! {"_id": key, "status": "pending", "last_error": error})
                .await
                .unwrap()
            {
                return row;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("debt {key} did not record {error}"))
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn production_outbox_settles_home_channel_and_credential_debts() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = Client::with_uri_str(uri).await.unwrap();
    let name = format!("se7_outbox_{}", uuid::Uuid::new_v4().simple());
    let db = client.database(&name);
    let store = Arc::new(
        crate::store::MongoSandboxStore::open(&client, &name)
            .await
            .unwrap(),
    );
    let peer = Arc::new(Peer::default());
    let (base, server) = serve(peer.clone()).await;
    let homes = NativeHomes::new(&base);
    let issuer = Arc::new(crate::auth::keys::KeyIssuer::new(
        reqwest::Client::new(),
        &base,
        "fixture",
    ));

    // Sandbox A owes all three external families; its connection is exclusive.
    let a = origin("sandbox-a");
    retiring_parent(&db, &a).await;
    let home_a = homes.confirmed_home("sandbox-a");
    publish(
        &client,
        &store,
        &a,
        vec![
            PendingIntent::CredentialRevoke(vec![CredentialTarget::Mint {
                mint_op_id: "sandbox-a-mint".into(),
                provider_identity: issuer.provider_identity(),
                request_digest: MINT_DIGEST.into(),
            }]),
            PendingIntent::ChannelUnbind(vec![unbind(
                "binding-a",
                "channel-a",
                "exclusive-connection",
            )]),
            PendingIntent::HomeStorageRelease(Box::new(home_a.clone())),
        ],
    )
    .await;
    put_bot(
        &db,
        &bot("bot-a", "binding-a", "channel-a", "exclusive-connection"),
    )
    .await;

    // Sandbox B's connection is still used by a live Bot of another Sandbox.
    let b = origin("sandbox-b");
    retiring_parent(&db, &b).await;
    publish(
        &client,
        &store,
        &b,
        vec![PendingIntent::ChannelUnbind(vec![unbind(
            "binding-b",
            "channel-b",
            "shared-connection",
        )])],
    )
    .await;
    put_bot(
        &db,
        &bot("bot-b", "binding-b", "channel-b", "shared-connection"),
    )
    .await;
    put_bot(
        &db,
        &bot("bot-c", "binding-c", "channel-c", "shared-connection"),
    )
    .await;

    // Sandbox C reopened its allocator after the debt was written, so its home stays.
    let c = origin("sandbox-c");
    retiring_parent(&db, &c).await;
    let home_c = homes.confirmed_home("sandbox-c");
    publish(
        &client,
        &store,
        &c,
        vec![PendingIntent::HomeStorageRelease(Box::new(home_c.clone()))],
    )
    .await;
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": "sandbox-c"},
            doc! {"$set": {"status": "active"}},
        )
        .await
        .unwrap();

    // Sandbox D owes a key-only credential with no exact issuer receipt.
    let d = origin("sandbox-d");
    retiring_parent(&db, &d).await;
    publish(
        &client,
        &store,
        &d,
        vec![PendingIntent::CredentialRevoke(vec![
            CredentialTarget::Key {
                provider_identity: issuer.provider_identity(),
                provider_key_id: "fixture-key-only".into(),
            },
        ])],
    )
    .await;

    // Compose exactly what `ControlPlaneComposition::assemble` composes.
    let local = "fixture-member";
    let crate::composition::agent_manager::ShardRouting {
        dispatch,
        membership,
        ..
    } = crate::composition::agent_manager::shard_routing(
        local,
        "https://example.invalid",
        None,
        &store,
    )
    .unwrap();
    let workers = Workers::new();
    let activity = workers.get("outbox");
    let mut outbox = Some(super::dependencies(
        &store,
        dispatch.clone(),
        membership.outbox_wake(),
        activity.clone(),
        super::OutboxEffects {
            adapter: Arc::new(homes),
            // `CHRONO_CREDENTIAL_RETIREMENT_RECEIPTS=true`: only exact receipts settle.
            credentials: Some(super::credential_effects(
                issuer.clone(),
                Arc::new(Grants),
                true,
                true,
            )),
            channels: Some((
                crate::gateway::GatewayBots::unbind_fixture(&base),
                Arc::new(Grants),
            )),
        },
    ));
    let dependencies = outbox.as_ref().unwrap();
    assert!(dependencies.credentials.as_ref().is_some_and(|c| {
        c.exact_keys.is_none() && c.settlement == CredentialSettlement::Receipts
    }));
    assert!(dependencies.channels.is_some());

    let wake = membership
        .post_commit_wake(None, dispatch, local.into())
        .unwrap();
    let mut shutdown = ShutdownCoordinator::new();
    membership.register(&mut shutdown);
    ControlPlaneComposition::register_outbox_worker(
        &mut outbox,
        &mut shutdown,
        OutboxWorker::spawn,
    );
    assert!(
        outbox.is_none(),
        "the generation consumed its Outbox worker"
    );
    ControlPlaneComposition::register_outbox_worker(&mut outbox, &mut shutdown, |_, _| {
        panic!("the generation already registered its Outbox worker")
    });
    for sandbox in ["sandbox-a", "sandbox-b", "sandbox-c", "sandbox-d"] {
        wake.committed(&SandboxId(sandbox.into()), WorkKind::Outbox);
    }

    let rows = db.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    let settled_keys = vec![
        a.debt_key(CompensationDebtKind::CredentialRevoke),
        a.debt_key(CompensationDebtKind::ChannelUnbind),
        a.debt_key(CompensationDebtKind::HomeStorageRelease),
        b.debt_key(CompensationDebtKind::ChannelUnbind),
    ];
    let settled = await_rows(&rows, &settled_keys, "settled").await;
    let fenced = await_error(
        &rows,
        &c.debt_key(CompensationDebtKind::HomeStorageRelease),
        "proof_unavailable",
    )
    .await;
    let key_only = await_error(
        &rows,
        &d.debt_key(CompensationDebtKind::CredentialRevoke),
        "proof_unavailable",
    )
    .await;

    let incomplete = shutdown.drain().await;
    let calls = peer.calls();
    let deletes = peer.deletes();
    server.abort();
    db.drop().await.unwrap();

    assert_eq!(incomplete, 0);
    assert_eq!(activity.snapshot().state, "stopped");
    for row in &settled {
        let evidence = row
            .get_document("settlement")
            .and_then(|settlement| settlement.get_str("evidence_id"))
            .unwrap();
        assert!(!evidence.is_empty(), "{row:?}");
        assert!(row.get("claim").is_none(), "{row:?}");
    }

    // The exclusive connection goes with its channel; the shared one stays live.
    assert!(deletes.contains(&"/v1/channels/channel-a?expected_version=7".to_owned()));
    assert!(deletes.contains(&"/v1/channel-connections/exclusive-connection".to_owned()));
    assert!(deletes.contains(&"/v1/channels/channel-b?expected_version=7".to_owned()));
    assert!(
        !deletes.iter().any(|uri| uri.contains("shared-connection")),
        "{deletes:?}"
    );
    assert!(
        !deletes
            .iter()
            .any(|uri| uri.starts_with("/v1/channels/channel-c")),
        "{deletes:?}"
    );

    // The mint retired through its exact NyxID receipt.
    assert!(calls.iter().any(|(method, uri)| *method == Method::GET
        && uri
            == &format!(
                "/api/v1/api-key-issuances/sandbox-a-mint/retirement?request_sha256={MINT_DIGEST}"
            )));

    // The home kept a durable cleanup plan bound to its claimed effect and
    // reached absence only after fresh observation of the exact claim.
    let home_row = settled
        .iter()
        .find(|row| {
            row.get_str("_id").unwrap() == a.debt_key(CompensationDebtKind::HomeStorageRelease)
        })
        .unwrap();
    let checkpoints = home_row.get_array("home_cleanup_checkpoints").unwrap();
    assert_eq!(checkpoints.len(), 1);
    assert!(calls.iter().any(|(method, uri)| {
        *method == Method::GET && uri.contains("/pods?") && uri.contains("sendInitialEvents=true")
    }));
    let claim_name = &home_a
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .name;
    assert!(
        calls
            .iter()
            .any(|(_, uri)| uri.contains(claim_name.as_str())),
        "the release must observe the exact original claim"
    );

    // A reopened allocator and a key-only target supply no release authority.
    assert!(fenced.get("home_cleanup_checkpoints").is_none());
    let claim_c = &home_c
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap()
        .claim
        .name;
    assert!(
        !calls.iter().any(|(_, uri)| uri.contains(claim_c.as_str())),
        "the fenced home must not reach the provider"
    );
    assert!(key_only.get("settlement").is_none());
    // Receipt settlement never lists or deletes keys directly.
    assert!(!calls
        .iter()
        .any(|(_, uri)| uri.starts_with("/api/v1/api-keys")));
}
