use super::*;
use async_trait::async_trait;
use layer2_core::sandbox::{
    store::{AgentLogStore, AgentStore, SandboxStore},
    AgentLogKind, SandboxHome,
};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
use std::sync::atomic::Ordering;

#[path = "submission_admission_tests/startup_fixture.rs"]
mod startup_fixture;

#[path = "submission_admission_tests/shared_writer.rs"]
mod shared_writer;

#[derive(Clone, Copy)]
pub(super) enum AdmissionFailure {
    KnownAborted,
    PublishConnection,
    RepeatedlyAborted,
    Conflict,
    Unavailable,
    LostCommitReply,
}

pub(super) struct AdmissionFailureStore {
    pub(super) inner: Arc<InMemorySandboxStore>,
    pub(super) first: AdmissionFailure,
    pub(super) attempts: Arc<std::sync::atomic::AtomicUsize>,
}

#[async_trait]
impl AgentCommandStore for AdmissionFailureStore {
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst);
        if attempt == 0 && matches!(self.first, AdmissionFailure::LostCommitReply) {
            AgentCommandStore::reserve_command(&*self.inner, request).await?;
            return Err(CommandLedgerError::Unavailable);
        }
        if attempt == 0 && matches!(self.first, AdmissionFailure::PublishConnection) {
            let id = &request.envelope.agent_id;
            let mut agent = self.inner.get_agent(id).await.unwrap().unwrap();
            assert_eq!(agent.status, AgentStatus::Starting);
            assert_eq!(request.expected_agent_revision, agent.revision);
            let at = layer2_core::now_rfc3339();
            let conversation_id = format!("conversation-{}", agent.id);
            self.inner
                .append_agent_log(
                    id,
                    at.clone(),
                    AgentLogKind::ConversationOpened {
                        conversation_id: conversation_id.clone(),
                        runtime_generation: 1,
                    },
                )
                .await
                .unwrap();
            let event = self
                .inner
                .append_agent_log(
                    id,
                    at.clone(),
                    AgentLogKind::StatusChanged {
                        from: AgentStatus::Starting,
                        to: AgentStatus::Ready,
                    },
                )
                .await
                .unwrap();
            let revision = agent.revision;
            assert_eq!(
                agent.work.warm_conversation_id.as_ref(),
                Some(&conversation_id)
            );
            agent.conversation.conversation_id = Some(conversation_id);
            agent.conversation.runtime_generation = Some(1);
            agent.work.settle(at.clone());
            agent.transition(AgentStatus::Ready, at, None).unwrap();
            agent.conversation.last_seq = event.seq;
            self.inner.save_agent(revision, agent).await.unwrap();
            assert_eq!(
                AgentCommandStore::reserve_command(&*self.inner, request)
                    .await
                    .unwrap_err(),
                CommandLedgerError::Conflict
            );
            return Err(CommandLedgerError::KnownAborted);
        }
        if attempt == 0
            || (matches!(self.first, AdmissionFailure::RepeatedlyAborted) && attempt < 3)
        {
            return Err(match self.first {
                AdmissionFailure::KnownAborted
                | AdmissionFailure::RepeatedlyAborted
                | AdmissionFailure::PublishConnection => CommandLedgerError::KnownAborted,
                AdmissionFailure::Conflict => CommandLedgerError::Conflict,
                AdmissionFailure::Unavailable | AdmissionFailure::LostCommitReply => {
                    CommandLedgerError::Unavailable
                }
            });
        }
        AgentCommandStore::reserve_command(&*self.inner, request).await
    }

    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        AgentCommandStore::get_admitted_command(&*self.inner, scope, key_sha256).await
    }

    async fn get_command(
        &self,
        id: &layer2_core::ids::AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        AgentCommandStore::get_command(&*self.inner, id).await
    }

    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        AgentCommandStore::get_response_command(&*self.inner, id).await
    }
}

async fn admission_fixture(
    first: AdmissionFailure,
) -> (
    Router,
    Arc<InMemorySandboxStore>,
    Arc<std::sync::atomic::AtomicUsize>,
) {
    let (router, store, attempts, _) =
        admission_fixture_with(first, Arc::new(super::Authority)).await;
    (router, store, attempts)
}

async fn admission_fixture_with<A>(
    first: AdmissionFailure,
    authority: Arc<A>,
) -> (
    Router,
    Arc<InMemorySandboxStore>,
    Arc<std::sync::atomic::AtomicUsize>,
    Arc<ResourceAccessService>,
)
where
    A: AgentCommandAdmissionAuthority + OrganizationAuthority + 'static,
{
    let (state, store) = fixtures::conversation_fixture().await;
    let (agent, logs) = if matches!(first, AdmissionFailure::PublishConnection) {
        (startup_fixture::prepared_agent(&store).await, vec![])
    } else {
        (
            fixtures::seeded_agent("agt_fixture", AgentStatus::Working, 3, Some(1)),
            vec![AgentLogKind::TurnStarted {
                turn_sequence: 1,
                origin_key: None,
                model: None,
            }],
        )
    };
    let sandbox_id = agent.sandbox_id.clone();
    fixtures::insert_agent(&store, agent, logs).await;
    let mut parent = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    let mut home = SandboxHome::reserve(
        &parent.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 8,
            template_name: "fixture-home".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.bind(HomeVolumeReceipt {
        native_authority: None,
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: "fixture-volume".into(),
        storage_generation: "fixture-volume-generation".into(),
    })
    .unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    parent.runtime.as_mut().unwrap().boot_id = Some("f".repeat(32));
    let revision = parent.revision;
    parent.revision += 1;
    store.save_sandbox(revision, parent).await.unwrap();
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let commands = AgentCommandService::new(
        Arc::new(AdmissionFailureStore {
            inner: store.clone(),
            first,
            attempts: attempts.clone(),
        }),
        access.clone(),
        authority,
    );
    let reads = state.reads.with_resource_access(access.clone());
    let router = crate::responses::v2::router(crate::responses::v2::ResponsesV2State::new(
        crate::agent_page::AgentPageOrigin::test(),
        commands,
        reads,
    ));
    (router, store, attempts, access)
}

#[tokio::test]
async fn gate3_known_aborted_followup_refreshes_once_and_receipt_is_recoverable() {
    let (router, store, attempts) = admission_fixture(AdmissionFailure::KnownAborted).await;
    let body = json!({"input":"Research follow-up", "stream":true});
    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/v2/agents/agt_fixture/responses",
            "owner-a",
            Some("same-key"),
            Some(body.clone()),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    let response_id = response.headers()["x-cma-response-id"].to_str().unwrap();
    let command_id = response.headers()["x-cma-command-id"].to_str().unwrap();
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
    let (status, receipt) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses/receipt",
        "owner-a",
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["receipt"]["response_id"], response_id);
    assert_eq!(receipt["receipt"]["command_id"], command_id);
}

#[tokio::test]
async fn first_responses_post_refreshes_after_connection_publication() {
    let (router, store, attempts) = admission_fixture(AdmissionFailure::PublishConnection).await;
    let path = "/api/v2/agents/agt_fixture/responses";
    let body = json!({"input":"First message after Ready", "stream":true, "store":true});
    let first = router
        .clone()
        .oneshot(request(
            Method::POST,
            path,
            "owner-a",
            Some("same-key"),
            Some(body.clone()),
        ))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    let (status, receipt) = read_json(
        &router,
        Method::POST,
        &format!("{path}/receipt"),
        "owner-a",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for (field, header) in [
        ("command_id", "x-cma-command-id"),
        ("response_id", "x-cma-response-id"),
    ] {
        assert_eq!(
            receipt["receipt"][field],
            first.headers()[header].to_str().unwrap()
        );
    }
    let replay = router
        .clone()
        .oneshot(request(
            Method::POST,
            path,
            "owner-a",
            Some("same-key"),
            Some(body),
        ))
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::OK);
    for header in ["x-cma-command-id", "x-cma-response-id"] {
        assert_eq!(replay.headers()[header], first.headers()[header]);
    }
    let changed = router
        .clone()
        .oneshot(request(
            Method::POST,
            path,
            "owner-a",
            Some("same-key"),
            Some(json!({"input":"Different prompt", "stream":true, "store":true})),
        ))
        .await
        .unwrap();
    // A changed ordinary message under an admitted key returns 422 (#4945).
    assert_eq!(changed.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let bytes = axum::body::to_bytes(changed.into_body(), 4096)
        .await
        .unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["error"]["code"], "agent_command_key_conflict");
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

#[tokio::test]
async fn gate3_generic_conflict_is_lookup_only() {
    let (router, store, attempts) = admission_fixture(AdmissionFailure::Conflict).await;
    let body = json!({"input":"Research follow-up", "stream":true});
    let (status, error) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses",
        "owner-a",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "agent_command_admission_conflict");
    for _ in 0..2 {
        let (status, receipt) = read_json(
            &router,
            Method::POST,
            "/api/v2/agents/agt_fixture/responses/receipt",
            "owner-a",
            Some(body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert!(receipt.is_null());
    }
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert!(store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn confirmed_aborts_allow_explicit_same_key_recovery() {
    let (router, store, attempts) = admission_fixture(AdmissionFailure::RepeatedlyAborted).await;
    let body = json!({"input":"Retained follow-up", "stream":true});
    let (status, error) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses",
        "owner-a",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["error"]["code"], "agent_command_admission_aborted");
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    let (status, receipt) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses/receipt",
        "owner-a",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(receipt.is_null());
    assert_eq!(attempts.load(Ordering::SeqCst), 3);

    let submit = || {
        router.clone().oneshot(request(
            Method::POST,
            "/api/v2/agents/agt_fixture/responses",
            "owner-a",
            Some("same-key"),
            Some(body.clone()),
        ))
    };
    let recovered = submit().await.unwrap();
    assert_eq!(recovered.status(), StatusCode::OK);
    let replayed = submit().await.unwrap();
    assert_eq!(replayed.status(), StatusCode::OK);
    for header in ["x-cma-response-id", "x-cma-command-id"] {
        assert!(recovered.headers().contains_key(header));
        assert_eq!(recovered.headers()[header], replayed.headers()[header]);
    }
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}

#[tokio::test]
async fn gate3_ambiguous_conflict_receipt_null_does_not_write_again() {
    let (router, store, attempts) = admission_fixture(AdmissionFailure::Unavailable).await;
    let body = json!({"input":"Research follow-up", "stream":true});
    let (status, error) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses",
        "owner-a",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(error["error"]["code"], "response_unavailable");
    let (receipt_status, receipt) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses/receipt",
        "owner-a",
        Some(body),
    )
    .await;
    assert_eq!(receipt_status, StatusCode::OK);
    assert!(receipt.is_null());
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    assert!(store
        .command_work_page(&PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
}

#[tokio::test]
async fn unknown_commit_recovers_an_exact_receipt_without_another_reservation() {
    let (router, store, attempts) = admission_fixture(AdmissionFailure::LostCommitReply).await;
    let body = json!({"input":"Message with a lost commit reply", "stream":true});
    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/v2/agents/agt_fixture/responses",
            "owner-a",
            Some("same-key"),
            Some(body.clone()),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
    let (status, lookup) = read_json(
        &router,
        Method::POST,
        "/api/v2/agents/agt_fixture/responses/receipt",
        "owner-a",
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        lookup["receipt"]["command_id"],
        response.headers()["x-cma-command-id"].to_str().unwrap()
    );
    assert_eq!(
        lookup["receipt"]["response_id"],
        response.headers()["x-cma-response-id"].to_str().unwrap()
    );
    assert_eq!(
        store
            .command_work_page(&PageRequest::default())
            .await
            .unwrap()
            .items
            .len(),
        1
    );
}
