use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use layer2_core::{
    resource_access::{
        CallerContext, MembershipError, OrganizationAuthority, OrganizationChoice,
        ResourceAccessService, ResourceAccessStore,
    },
    sandbox::{
        agent_artifacts::{AgentArtifactService, PublishAgentArtifact},
        answer_deliverables::{AnswerDeliverableService, DeliverableAccess, DeliverableResource},
        store::AgentReadQueryStore,
        AgentReadService,
    },
};
use serde_json::Value;
use tower::ServiceExt;

pub(super) const START: u64 = 3;

struct PersonalAuthority;

#[async_trait::async_trait]
impl OrganizationAuthority for PersonalAuthority {
    async fn organization_choices(
        &self,
        _: &Caller,
        _: &str,
    ) -> Result<Vec<OrganizationChoice>, MembershipError> {
        Err(MembershipError::Unavailable)
    }

    async fn organization_context(
        &self,
        _: &Caller,
        _: &str,
        _: &SubjectId,
    ) -> Result<CallerContext, MembershipError> {
        Err(MembershipError::Unavailable)
    }
}

pub(super) struct Fixture {
    pub(super) client: Client,
    pub(super) name: String,
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) agent: Agent,
    router: Router,
    pub(super) answer: u64,
    pub(super) reference: Value,
    pub(super) commands: Arc<Mutex<Vec<Document>>>,
}

impl Fixture {
    pub(super) async fn new(span: u64, suffix: u64, tool_bytes: usize) -> Self {
        Self::with_log_observer(span, suffix, tool_bytes, |_| {}).await
    }

    pub(super) async fn with_log_observer(
        span: u64,
        suffix: u64,
        tool_bytes: usize,
        observe: impl Fn(i64) + Send + Sync + 'static,
    ) -> Self {
        let commands = Arc::new(Mutex::new(Vec::new()));
        let observed = commands.clone();
        let handler = EventHandler::callback(move |event| {
            if let CommandEvent::Started(event) = event {
                if event.command_name == "find" || event.command_name == "getMore" {
                    let mut trace = observed.lock().unwrap();
                    if let Ok(filter) = event.command.get_document("filter") {
                        trace.push(doc! {
                            "find": event.command.get("find").unwrap().clone(),
                            "seq": filter.get("seq").cloned().unwrap_or(Bson::Null),
                        });
                    } else {
                        trace.push(doc! {"cursor":true});
                    }
                }
                if event.command.get_str("find").ok() == Some(AGENT_LOG) {
                    if let Ok(seq) = event
                        .command
                        .get_document("filter")
                        .and_then(|filter| filter.get_i64("seq"))
                    {
                        observe(seq);
                    }
                }
            }
        });
        let client = monitored_client(handler).await;
        let name = format!("cma_legacy_answer_{}", uuid::Uuid::new_v4().simple());
        let (mut store, target) =
            super::super::super::resource_access_tests::fixture(&client, &name).await;
        let mut agent = store
            .resource_access_snapshot(&target)
            .await
            .unwrap()
            .lineage
            .agent
            .unwrap();
        let db = client.database(&name);
        let mut pending = legacy_answer_proofs::inspect(&db).await.unwrap();
        assert_eq!(pending.len(), 1);
        let (collection, index) = pending.pop().unwrap();
        assert_eq!(collection, legacy_answer::COLLECTION);
        assert!(legacy_answer_proofs::create(&db, index.clone())
            .await
            .unwrap());
        assert!(!legacy_answer_proofs::create(&db, index).await.unwrap());
        let deletions = MongoAccountDeletionStore::open(&db).await.unwrap();
        assert!(!deletions.erasing(&agent.owner).await.unwrap());

        let end = START + span;
        let answer = end - suffix;
        agent.conversation.last_seq = end;
        commands.lock().unwrap().clear();
        assert!(store
            .agent_log_prepared_answer(&agent, answer)
            .await
            .unwrap()
            .is_none());
        assert!(commands
            .lock()
            .unwrap()
            .iter()
            .all(|command| { command.get_str("find").ok() != Some(legacy_answer::COLLECTION) }));
        // The disposable CI replica set has no authenticated runtime user.
        store.legacy_answer_proofs = true;
        let store = Arc::new(store);
        let artifacts = AgentArtifactService::new(
            store.clone(),
            Arc::new(ResourceAccessService::new(
                store.clone(),
                Arc::new(PersonalAuthority),
            )),
        );
        let reads = AgentReadService::new(
            store.clone(),
            Arc::new(crate::projections::UnavailableSandboxResources),
        );
        let service = AnswerDeliverableService::new(reads, artifacts.clone());
        let caller = Caller::new(
            agent.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let artifact = artifacts
            .publish(
                &caller,
                None,
                None,
                &agent.id,
                "fixture-result",
                PublishAgentArtifact {
                    name: "result.txt".into(),
                    media_type: "text/plain".into(),
                    content_base64: "YWJj".into(),
                },
            )
            .await
            .unwrap();
        let description = service
            .describe(
                &DeliverableAccess {
                    caller: &caller,
                    context: None,
                    credential: None,
                    document_token: None,
                },
                &agent.id,
                DeliverableResource::AgentArtifact { id: artifact.id },
            )
            .await
            .unwrap();
        let marker = description.marker;
        let reference = serde_json::to_value(description.reference).unwrap();

        for first in (START..=end).step_by(64) {
            let documents = (first..=(first + 63).min(end)).map(|seq| {
                let kind = match seq {
                    START => AgentLogKind::TurnStarted {
                        turn_sequence: START,
                        model: None,
                        origin_key: None,
                    },
                    4 => AgentLogKind::OwnerMessage {
                        content: "Produce a result".into(),
                    },
                    seq if seq == answer => AgentLogKind::AgentMessage {
                        content: format!("Final answer\n{marker}\n{marker}"),
                    },
                    seq if seq == end => AgentLogKind::TurnCompleted {
                        turn_sequence: START,
                    },
                    _ => AgentLogKind::ToolCallStarted {
                        call_id: format!("call-{seq}"),
                        title: "x".repeat(tool_bytes),
                        kind: "other".into(),
                        status: "completed".into(),
                    },
                };
                log_document(&AgentLogEntry {
                    agent_id: agent.id.clone(),
                    seq,
                    appended_at: NOW.into(),
                    kind,
                })
                .unwrap()
            });
            store.agent_log.insert_many(documents).await.unwrap();
        }
        store
            .agents
            .update_one(
                doc! {"_id":agent.id.as_str()},
                doc! {"$set":{"last_seq":end as i64,"record.conversation.last_seq":end as i64}},
            )
            .await
            .unwrap();
        let router = layer1_public::rest::answer_deliverables_router(service);
        Self {
            client,
            name,
            store,
            agent,
            router,
            answer,
            reference,
            commands,
        }
    }

    pub(super) async fn request(&self, subject: SubjectId) -> (StatusCode, Value) {
        let response = self.get(subject, "").await;
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    pub(super) async fn get(&self, subject: SubjectId, suffix: &str) -> axum::response::Response {
        let mut request = Request::builder()
            .uri(format!(
                "/api/v1/agents/{}/answers/event:{}/deliverables{suffix}",
                self.agent.id, self.answer
            ))
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(subject));
        request
            .extensions_mut()
            .insert(Authorization::new([Capability::UseOwnSandboxes]));
        self.router.clone().oneshot(request).await.unwrap()
    }

    pub(super) async fn advance(&self) -> Result<&'static str, SandboxStoreError> {
        self.advance_with(&self.client).await
    }

    pub(super) async fn advance_with(
        &self,
        client: &Client,
    ) -> Result<&'static str, SandboxStoreError> {
        legacy_answer::advance(
            client,
            &client.database(&self.name),
            self.agent.id.as_str(),
            self.answer,
        )
        .await
    }

    pub(super) async fn prepare(&self) {
        self.prepare_with(&self.client).await;
    }

    pub(super) async fn prepare_with(&self, client: &Client) {
        for _ in 0..256 {
            match self.advance_with(client).await.unwrap() {
                "ready" => return,
                "preparing" => (),
                status => panic!("unexpected preparation state {status}"),
            }
        }
        panic!("preparation cursor failed to reach completion");
    }

    pub(super) async fn replace(&self, sequence: u64, kind: AgentLogKind) {
        let row = log_document(&AgentLogEntry {
            agent_id: self.agent.id.clone(),
            seq: sequence,
            appended_at: NOW.into(),
            kind,
        })
        .unwrap();
        self.store
            .agent_log
            .replace_one(doc! {"_id": row.get("_id").unwrap().clone()}, row)
            .await
            .unwrap();
    }

    pub(super) fn assert_one_reference(&self, status: StatusCode, list: &Value) {
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["turn_sequence"], START);
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert_eq!(list["items"][0]["reference"], self.reference);
    }

    pub(super) async fn cleanup(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}
