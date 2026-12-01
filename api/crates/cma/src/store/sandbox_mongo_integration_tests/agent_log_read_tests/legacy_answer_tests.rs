use super::*;
use crate::store::{
    account_deletions::MongoAccountDeletionStore, legacy_answer, migrations::legacy_answer_proofs,
};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use layer2_core::{
    account_deletion::AccountDeletionStore,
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

const START: u64 = 3;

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

struct Fixture {
    client: Client,
    name: String,
    store: Arc<MongoSandboxStore>,
    agent: Agent,
    router: Router,
    answer: u64,
    reference: Value,
    commands: Arc<Mutex<Vec<Document>>>,
}

impl Fixture {
    async fn new(span: u64, suffix: u64, tool_bytes: usize) -> Self {
        let (_, name) = database("legacy_answer").await;
        let commands = Arc::new(Mutex::new(Vec::new()));
        let observed = commands.clone();
        let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
            .await
            .unwrap();
        options.command_event_handler = Some(EventHandler::callback(move |event| {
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
            }
        }));
        let client = Client::with_options(options).unwrap();
        let (mut store, target) =
            super::super::resource_access_tests::fixture(&client, &name).await;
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
        assert!(store
            .agent_log_prepared_answer(&agent, answer)
            .await
            .unwrap()
            .is_none());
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
        agent.conversation.last_seq = end;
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

    async fn request(&self, subject: SubjectId) -> (StatusCode, Value) {
        let mut request = Request::builder()
            .uri(format!(
                "/api/v1/agents/{}/answers/event:{}/deliverables",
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
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn advance(&self) -> Result<&'static str, SandboxStoreError> {
        legacy_answer::advance(
            &self.client,
            &self.client.database(&self.name),
            self.agent.id.as_str(),
            self.answer,
        )
        .await
    }

    async fn prepare(&self) {
        for _ in 0..256 {
            match self.advance().await.unwrap() {
                "ready" => return,
                "preparing" => (),
                status => panic!("unexpected preparation state {status}"),
            }
        }
        panic!("preparation cursor failed to reach completion");
    }

    async fn replace(&self, sequence: u64, kind: AgentLogKind) {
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

    fn assert_one_reference(&self, status: StatusCode, list: &Value) {
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["turn_sequence"], START);
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
        assert_eq!(list["items"][0]["reference"], self.reference);
    }

    async fn cleanup(self) {
        self.client.database(&self.name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn prepared_legacy_answers_return_unique_references_at_any_turn_length() {
    for (span, suffix, tool_bytes, requires_preparation) in [
        (2048, 1, 8, false),
        (2049, 1, 8, true),
        (10_000, 1, 8, true),
        (132, 128, 8, false),
        (133, 129, 8, true),
        (22, 1, 200_000, false),
        (24, 1, 200_000, true),
        (5, 1, 4 * 1024 * 1024, true),
    ] {
        let fixture = Fixture::new(span, suffix, tool_bytes).await;
        let owner = &fixture.agent.owner;
        let (status, result) = fixture.request(owner.clone()).await;
        if requires_preparation {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{result}");
            assert_eq!(result["code"], "answer_preparation_required");
            assert!(result.get("items").is_none());
            assert_eq!(fixture.advance().await.unwrap(), "preparing");
            assert!(fixture
                .store
                .agent_log_prepared_answer(&fixture.agent, fixture.answer)
                .await
                .unwrap()
                .is_none());
        } else {
            fixture.assert_one_reference(status, &result);
        }
        fixture.prepare().await;
        assert_eq!(fixture.advance().await.unwrap(), "ready");
        fixture.commands.lock().unwrap().clear();
        let (status, list) = fixture.request(owner.clone()).await;
        fixture.assert_one_reference(status, &list);
        let points: Vec<_> = fixture
            .commands
            .lock()
            .unwrap()
            .iter()
            .filter(|command| command.get_str("find").ok() == Some(AGENT_LOG))
            .map(|command| command.get_i64("seq").unwrap())
            .collect();
        assert_eq!(
            points,
            [START as i64, fixture.answer as i64, (START + span) as i64]
        );
        assert_eq!(
            fixture.request(SubjectId::new("other-owner")).await.0,
            StatusCode::NOT_FOUND
        );
        fixture.cleanup().await;
    }
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_answer_preparation_refuses_damaged_or_nonfinal_turns() {
    let fixture = Fixture::new(2049, 129, 8).await;
    let missing = fixture.answer - 65;
    assert_eq!(fixture.advance().await.unwrap(), "preparing");
    let row = fixture
        .store
        .agent_log
        .find_one_and_delete(doc! {"agent_id":fixture.agent.id.as_str(),"seq":missing as i64})
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        fixture.advance().await,
        Err(SandboxStoreError::Corrupt(_) | SandboxStoreError::SequenceConflict)
    ));
    fixture.store.agent_log.insert_one(row).await.unwrap();

    fixture
        .replace(
            fixture.answer + 128,
            AgentLogKind::AgentMessage {
                content: "A later message".into(),
            },
        )
        .await;
    let mut refusal = Ok("preparing");
    for _ in 0..64 {
        match fixture.advance().await {
            Ok("preparing") => (),
            other => {
                refusal = other;
                break;
            }
        }
    }
    assert_eq!(refusal, Err(SandboxStoreError::NotFound));
    assert!(fixture
        .store
        .agent_log_prepared_answer(&fixture.agent, fixture.answer)
        .await
        .unwrap()
        .is_none());
    fixture
        .replace(
            fixture.answer + 128,
            AgentLogKind::ModeChanged {
                mode: "code".into(),
            },
        )
        .await;
    fixture.prepare().await;
    let terminal_sequence = fixture.agent.conversation.last_seq;
    fixture
        .replace(
            terminal_sequence,
            AgentLogKind::TurnCompleted {
                turn_sequence: START + 1,
            },
        )
        .await;
    assert!(matches!(
        fixture
            .store
            .agent_log_prepared_answer(&fixture.agent, fixture.answer)
            .await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    fixture
        .replace(
            terminal_sequence,
            AgentLogKind::TurnCompleted {
                turn_sequence: START,
            },
        )
        .await;
    let db = fixture.client.database(&fixture.name);
    let deletions = MongoAccountDeletionStore::from_database(&db);
    deletions
        .request(&fixture.agent.owner, "erase-fixture", NOW)
        .await
        .unwrap();
    assert_eq!(
        fixture.advance().await,
        Err(SandboxStoreError::AccountDeletionInProgress)
    );
    assert!(matches!(
        fixture
            .store
            .agent_log_prepared_answer(&fixture.agent, fixture.answer)
            .await,
        Err(SandboxStoreError::AccountDeletionInProgress)
    ));
    fixture.cleanup().await;
}
