//! Exercise public command admission against the same pending question.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use cma_conversation_service::AgentOperationService;
use layer2_core::sandbox::{
    AgentContextService, AgentReadService, AgentService,
    FixedSandboxCredentialPrerequisite, SandboxPolicy, SandboxService,
};
use layer3_adapter::{
    PermissionLocator, PermissionRequest, RequestPermissionRequest, ToolCallUpdate,
    ToolCallUpdateFields,
};
use serde_json::{json, Value};
use std::time::Duration;
use tower::ServiceExt;

struct Fixture {
    store: Arc<MongoSandboxStore>,
    agent: Agent,
    target: TargetedResponse,
    app: Router,
    context: CallerContext,
}

impl Fixture {
    async fn open(client: &Client, name: &str, target: &str) -> Self {
        let store = MongoSandboxStore::open(client, name).await.unwrap();
        let mut parent = active_sandbox("sbx_commands");
        parent
            .credential
            .queue_revoke("previous".into(), NOW.into());
        let mut pending = parent.credential.current.clone().unwrap();
        pending.generation = 2;
        pending.provider_key_id = "pending".into();
        parent.credential.key_generation = 2;
        parent.credential.pending = Some(pending);
        let agent = ready_agent(&parent, target);
        if target == "agt_sibling" {
            // Both Agents have the same credential boundary.
            insert_agent(&store, &ready_agent(&parent, "agt_commands"), NOW).await;
        }
        store.create_sandbox(parent.clone()).await.unwrap();
        insert_agent(&store, &agent, NOW).await;
        let mut other = active_sandbox("sbx_other");
        other.credential.current.as_mut().unwrap().provider_key_id = "other".into();
        store.create_sandbox(other).await.unwrap();
        let (store, agent, control, _) = compose_active(store, agent, parent).await;
        let store = Arc::new(store);
        DurableAgentUpdateRecorder::new(store.clone())
            .record_update(
                &agent.id,
                1,
                &mut AgentMessageAssembly::default(),
                &ConversationUpdate::Asked(PermissionRequest {
                    id: "question".into(),
                    locator: Some(PermissionLocator::new("fixture-locator")),
                    request: RequestPermissionRequest::new(
                        "conversation",
                        ToolCallUpdate::new("call", ToolCallUpdateFields::new().title("Read file")),
                        vec![],
                    ),
                }),
                layer2_core::now_rfc3339(),
            )
            .await
            .unwrap();
        let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        let (commands, context) = public_service(&store, &agent).await;
        let reads = AgentReadService::new(
            store.clone(),
            Arc::new(crate::projections::UnavailableSandboxResources),
        )
        .with_resource_access(Arc::new(ResourceAccessService::new(
            store.clone(),
            Arc::new(Authority),
        )));
        let origin =
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap();
        let profiles = Arc::new(layer2_core::profiles::InMemoryProfileStore::default());
        let runtime = Arc::new(crate::sandbox::LiveAgentRegistry::default());
        let agents = AgentService::new(
            store.clone(),
            profiles.clone(),
            runtime.clone(),
            Default::default(),
        );
        let operations = AgentOperationService::new(store.clone(), runtime);
        let services = AgentContextService::new(
            SandboxService::new(
                store.clone(),
                profiles.clone(),
                SandboxPolicy::default(),
                Arc::new(FixedSandboxCredentialPrerequisite::Ready),
            ),
            WorkspaceService::new(store.clone(), profiles.clone()),
            agents.clone(),
            profiles,
            Arc::new(layer2_core::PlatformDefaults::default()),
        );
        let conversation = layer1_public::AgentConversationState::new(
            origin.clone(),
            reads.clone(),
            operations.clone(),
            services,
        )
        .with_commands(commands.clone());
        let app = layer1_public::rest::agent_router(
            layer1_public::rest::AgentRoutesState::new(
                origin.clone(),
                agents,
                reads.clone(),
                operations,
                Arc::new(
                    crate::store::MongoOperationStore::open(client, name)
                        .await
                        .unwrap(),
                ),
            )
            .with_commands(commands.clone()),
        )
        .merge(layer1_public::agui::router(conversation))
        .merge(layer1_public::responses::v2::router(
            layer1_public::responses::v2::ResponsesV2State::new(origin, commands, reads),
        ));
        Self {
            store,
            agent,
            target: control.target,
            app,
            context,
        }
    }

    async fn count(&self) -> u64 {
        self.store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap()
    }

    async fn submit(&self, route: &str, decision: &str, who: &str, key: Option<&str>, allow: bool) {
        let mut context = self.context.clone();
        let proxy = who.starts_with("proxy") || who.starts_with("signed");
        if who != "browser" {
            context.actor = ResourceActor::Api {
                subject: self.agent.owner.clone(),
                delegation_id: None,
            };
            context.credential_source = if proxy {
                CredentialSource::IdentityProxy {
                    grant_digest: [1; 32],
                }
            } else {
                CredentialSource::Independent { expires_at: None }
            };
        }
        let id = &self.agent.id;
        let (path, body) = match route {
            "message" => (
                format!("/api/v1/agents/{id}/input"),
                json!({"text":"Another request"}),
            ),
            "v1" => (
                format!("/api/v1/agents/{id}/approvals/question"),
                json!({"decision":decision}),
            ),
            "agui" => (
                "/api/v1/agui/run".into(),
                json!({"threadId":id.as_str(),
                "resume":[{"interruptId":"question","status":"resolved","payload":{"decision":decision}}]}),
            ),
            _ => (
                format!(
                    "/api/v2/agents/{id}/responses/{}/controls",
                    self.target.response_id
                ),
                json!({"turn_sequence":self.target.turn_sequence,"expected_agent_revision":self.agent.revision,
                "command":match decision {
                    "interrupt" => json!({"type":"cancel"}),
                    "steer" => json!({"type":"steer","text":"Focus here"}),
                    _ => json!({"type":"resolve_approval","approval_id":"question","decision":decision})
                }}),
            ),
        };
        let before = self.count().await;
        let case = format!("{route}-{decision}-{who}");
        let replay = if who == "replay-own" {
            format!("{route}-{decision}-outside")
        } else {
            case.clone()
        };
        let request = Request::post(path)
            .header("content-type", "application/json")
            .header("idempotency-key", &replay)
            .extension(layer1_public::AuthenticatedSubject(
                context.caller.subject.clone(),
            ))
            .extension(context.caller.authorization.clone())
            .extension(context)
            .extension(layer1_public::DelegatedCredential::new("fixture".into()))
            .body(Body::from(body.to_string()))
            .unwrap();
        let origin = match who {
            "owner-token" | "browser" | "signed-person" => ApprovalOrigin::Person,
            _ => ApprovalOrigin::AgentKey {
                id: key.map(str::to_owned),
                sha256: (!proxy).then(|| {
                    if who == "supplied" {
                        "b".repeat(64)
                    } else {
                        "a".repeat(64)
                    }
                }),
            },
        };
        let response = origin.scope(self.app.clone().oneshot(request));
        // A successful stream waits for runtime delivery. This fixture has no
        // worker, so observe its durable receipt and stop waiting there.
        let response = if route == "agui" && allow {
            tokio::select! {
                result = response => panic!("{case}: stream returned {:?}", result.unwrap().status()),
                result = tokio::time::timeout(Duration::from_secs(10), async {
                    while self.count().await == before {tokio::time::sleep(Duration::from_millis(10)).await;}
                }) => {result.expect(&case); None},
            }
        } else {
            Some(
                tokio::time::timeout(Duration::from_secs(10), response)
                    .await
                    .expect(&case)
                    .unwrap(),
            )
        };
        if let Some(response) = response {
            let status = response.status();
            let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap_or_default();
            if allow {
                assert_eq!(status, StatusCode::ACCEPTED, "{case}: {value}");
            } else {
                assert_eq!(status, StatusCode::FORBIDDEN, "{case}: {value}");
                let (code, detail) = if route == "v2" {
                    (&value["error"]["code"], &value["error"]["message"])
                } else {
                    (&value["code"], &value["detail"])
                };
                assert_eq!(code, "approval_requires_external_caller", "{case}: {value}");
                let detail = detail.as_str().unwrap();
                assert!(
                    detail.contains("owner") && detail.contains("outside"),
                    "{case}"
                );
            }
        }
        assert_eq!(self.count().await, before + u64::from(allow), "{case}");
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approval_origin_matrix_covers_every_answer_and_preserves_other_controls() {
    for route in ["v1", "v2", "agui"] {
        let (client, name) = database("approval_origin").await;
        let f = Fixture::open(&client, &name, "agt_commands").await;
        let (_, sibling_name) = database("approval_sibling").await;
        let sibling = Fixture::open(&client, &sibling_name, "agt_sibling").await;
        for (who, key, allow) in [
            ("own", Some("provider-key"), false),
            ("proxy-own", Some("provider-key"), false),
            ("sibling", Some("provider-key"), false),
            ("proxy-sibling", Some("provider-key"), false),
            ("signed-own", Some("provider-key"), false),
            ("pending", Some("pending"), false),
            ("rotated", Some("previous"), false),
            ("proxy-rotated", Some("previous"), false),
            ("unknown", None, false),
            ("proxy-unknown", None, false),
            ("other-sandbox", Some("other"), true),
            ("proxy-other-sandbox", Some("other"), true),
            ("outside", Some("external"), true),
            ("replay-own", Some("provider-key"), false),
            ("proxy-outside", Some("external"), true),
            ("signed-chat", Some("chat"), true),
            ("signed-person", None, true),
            ("owner-token", None, true),
            ("browser", None, true),
        ] {
            for decision in ["allow", "deny", "abort"] {
                let target = if who.ends_with("sibling") {
                    &sibling
                } else {
                    &f
                };
                target.submit(route, decision, who, key, allow).await;
            }
        }
        if route == "v2" {
            f.submit("v2", "steer", "own", Some("provider-key"), true)
                .await;
            f.submit("v2", "interrupt", "own", Some("provider-key"), true)
                .await;
            f.submit("message", "input", "own", Some("provider-key"), true)
                .await;
        }
        client.database(&sibling_name).drop().await.unwrap();
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approval_origin_refuses_unsettled_issuance_and_detached_revocation() {
    let (client, name) = database("approval_unsettled").await;
    let f = Fixture::open(&client, &name, "agt_commands").await;
    let db = client.database(&name);
    let id = f.agent.sandbox_id.as_str();
    for (who, key, held) in [
        ("accepted", "publishing", "publishing".to_owned()),
        (
            "supplied",
            "outside",
            format!("provided-{}", "b".repeat(64)),
        ),
    ] {
        db.collection::<Document>(SANDBOX_CREDENTIALS)
            .insert_one(doc! {"_id":format!("{id}:{who}"),"sandbox_id":id,"provider_key_id":held})
            .await
            .unwrap();
        f.submit("v1", "allow", who, Some(key), false).await;
        if who == "supplied" {
            f.submit("v1", "deny", "signed-chat", Some("chat"), false)
                .await;
            f.submit("v1", "deny", "outside", Some("external"), true)
                .await;
        }
        db.collection::<Document>(SANDBOX_CREDENTIALS)
            .delete_one(doc! {"_id": format!("{id}:{who}")})
            .await
            .unwrap();
    }
    db.collection::<Document>(SANDBOX_CREDENTIAL_REVOCATIONS)
        .insert_one(doc! {"_id":format!("{id}:old"),"sandbox_id":id,"provider_key_id":"old"})
        .await
        .unwrap();
    f.submit("v1", "deny", "detached", Some("old"), false).await;
    f.submit("v2", "deny", "signed-chat", Some("chat"), true)
        .await;
    f.store
        .sandboxes
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"credential_issuance_fence":1_i64}},
        )
        .await
        .unwrap();
    f.submit("v2", "allow", "outside", Some("external"), false)
        .await;
    f.store
        .sandboxes
        .update_one(
            doc! {"_id":id},
            doc! {"$unset":{"credential_issuance_fence":""}},
        )
        .await
        .unwrap();
    db.collection::<Document>(crate::store::sandbox_credentials::issuance::COLLECTION)
        .insert_one(doc!{"_id":id,"document_schema_version":1_i64,"record":{
            "operation_id":"a".repeat(64),"sandbox_id":id,"owner":f.agent.owner.as_str(),"generation":3_i64,
            "identity":{"kind":"legacy_unobserved"},"original_holder":"fixture","original_fence":1_i64,
            "created_at":NOW,"next_check_at":NOW,"state":"unknown"
        }}).await.unwrap();
    let intent = db
        .collection::<Document>(crate::store::sandbox_credentials::issuance::COLLECTION)
        .find_one(doc! {"_id":id})
        .await
        .unwrap()
        .unwrap();
    assert!(crate::store::sandbox_credentials::decode_issuance_record(intent).is_ok());
    for route in ["v1", "v2", "agui"] {
        f.submit(route, "abort", "signed-chat", Some("chat"), false)
            .await;
        f.submit(route, "abort", "browser", None, true).await;
    }
    client.database(&name).drop().await.unwrap();
}
