//! Run an ordinary public Append while the actual bound setup writer commits.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use cma_conversation_domain::command_readiness::CommandReadiness;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use layer2_core::sandbox::{
    AgentReadService, SandboxResourceReadError, SandboxResourceReader, SandboxResourceReading,
};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use tower::ServiceExt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Order {
    SetupWins,
    ConfirmedBeforeRefresh,
    ConfirmedDuringRecovery,
    UserWins,
    TaskWins,
    Stop,
    Pinned,
    LostCommitReply,
    UnknownAbort,
    SecondAbort,
    AbortsExhausted,
    ReceiptUnavailable,
    ReceiptCorrupt,
}

struct RaceStore {
    inner: Arc<MongoSandboxStore>,
    worker: Arc<AgentCommandWorker>,
    setup: AgentCommandId,
    gate: Arc<fixture::SetupSendGate>,
    armed: AtomicBool,
    order: Order,
    reserves: AtomicUsize,
    recovered: AtomicBool,
    first_request: Mutex<Option<CommandReservation>>,
    task: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
}

#[async_trait::async_trait]
impl AgentCommandStore for RaceStore {
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        let attempt = self.reserves.fetch_add(1, Ordering::SeqCst);
        {
            let mut first = self.first_request.lock().unwrap();
            if attempt == 0 {
                *first = Some(request.clone());
            } else if let Some(original) = first.as_ref() {
                assert_eq!(request.envelope, original.envelope);
                assert_eq!(request.response_id, original.response_id);
                assert_eq!(request.key_sha256, original.key_sha256);
                assert_eq!(request.queue_deadline, original.queue_deadline);
                assert_eq!(request.admitted_at, original.admitted_at);
                assert!(request.expected_agent_revision > original.expected_agent_revision);
            }
        }
        if self.armed.swap(false, Ordering::SeqCst) {
            let worker = self.worker.clone();
            let setup = self.setup.clone();
            let task = tokio::spawn(async move {
                for _ in 0..2 {
                    worker.run_one(&setup).await.unwrap();
                }
            });
            *self.task.lock().await = Some(task);
            tokio::time::timeout(Duration::from_secs(5), self.gate.entered.notified())
                .await
                .unwrap();
            if self.order == Order::Stop {
                let current = self
                    .inner
                    .get_agent(&request.envelope.agent_id)
                    .await
                    .unwrap()
                    .unwrap();
                self.inner
                    .schedule_agent_stop(AgentStopRequest {
                        target: AgentControlTarget::from(&current),
                        reason: AgentStopReason::Owner,
                        requested_at: layer2_core::now_rfc3339(),
                    })
                    .await
                    .unwrap();
            }
            let result = self.inner.reserve_command(request).await;
            if self.order == Order::Stop {
                assert!(matches!(&result, Err(CommandLedgerError::NotAdmissible)));
                return result;
            }
            assert_eq!(result.unwrap_err(), CommandLedgerError::KnownAborted);
            if self.order == Order::ConfirmedBeforeRefresh {
                self.gate.release.notify_one();
                self.task.lock().await.take().unwrap().await.unwrap();
            }
            return Err(
                if matches!(
                    self.order,
                    Order::UnknownAbort | Order::ReceiptUnavailable | Order::ReceiptCorrupt
                ) {
                    CommandLedgerError::Unavailable
                } else {
                    CommandLedgerError::KnownAborted
                },
            );
        }
        // Attempt zero observed the real setup write. Abort one or both refreshes.
        if matches!(
            (self.order, attempt),
            (Order::SecondAbort, 1) | (Order::AbortsExhausted, 1 | 2)
        ) {
            return Err(CommandLedgerError::KnownAborted);
        }
        let result = self.inner.reserve_command(request).await;
        if matches!(
            self.order,
            Order::LostCommitReply | Order::ConfirmedDuringRecovery
        ) && attempt == 1
            && result.is_ok()
        {
            return Err(CommandLedgerError::Unavailable);
        }
        result
    }
    async fn get_admitted_command(
        &self,
        scope: &str,
        key: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        // Uncertain writes recover by idempotency key before opening the stream.
        if self.reserves.load(Ordering::SeqCst) > 0 {
            self.recovered.store(true, Ordering::SeqCst);
            match self.order {
                Order::ReceiptUnavailable => return Err(CommandLedgerError::Unavailable),
                Order::ReceiptCorrupt => return Err(CommandLedgerError::Corrupt),
                Order::ConfirmedDuringRecovery => {
                    if let Some(task) = self.task.lock().await.take() {
                        self.gate.release.notify_one();
                        task.await.unwrap();
                    }
                }
                _ => {}
            }
        }
        self.inner.get_admitted_command(scope, key).await
    }
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_command(id).await
    }
    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_response_command(id).await
    }
}

struct NoResources;
#[async_trait::async_trait]
impl SandboxResourceReader for NoResources {
    async fn sandbox_resources(
        &self,
        _: &Sandbox,
    ) -> Result<SandboxResourceReading, SandboxResourceReadError> {
        panic!("Append admission does not need runtime resources")
    }
}

fn submit(
    router: &Router,
    f: &Fixture,
    receipt: bool,
) -> impl std::future::Future<Output = axum::response::Response> {
    let mut request = Request::builder()
        .method("POST")
        .uri(format!(
            "/api/v2/agents/{}/responses{}",
            f.agent.id,
            if receipt { "/receipt" } else { "" }
        ))
        .header("content-type", "application/json")
        .header("idempotency-key", "owner-after-ready")
        .body(Body::from(
            r#"{"input":"Owner follow-up","stream":true,"store":true}"#,
        ))
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(
            f.owner.caller.subject.clone(),
        ));
    request
        .extensions_mut()
        .insert(f.owner.caller.authorization.clone());
    request.extensions_mut().insert(f.owner.clone());
    request
        .extensions_mut()
        .insert(layer1_public::DelegatedCredential::new("fixture".into()));
    let router = router.clone();
    async move { router.oneshot(request).await.unwrap() }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn onboarding_setup_fence_race_admits_one_public_append() {
    for order in [
        Order::SetupWins,
        Order::ConfirmedBeforeRefresh,
        Order::ConfirmedDuringRecovery,
        Order::UserWins,
        Order::TaskWins,
        Order::LostCommitReply,
        Order::SecondAbort,
    ] {
        Box::pin(admission_case(order)).await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn onboarding_setup_fence_race_preserves_refusals() {
    for order in [
        Order::Stop,
        Order::Pinned,
        Order::UnknownAbort,
        Order::AbortsExhausted,
        Order::ReceiptUnavailable,
        Order::ReceiptCorrupt,
    ] {
        Box::pin(admission_case(order)).await;
    }
}

async fn admission_case(order: Order) {
    let purpose = if order == Order::TaskWins {
        FirstMessagePurpose::Task
    } else {
        FirstMessagePurpose::Setup
    };
    let f = Fixture::for_setup_race(purpose).await;
    let policy = super::super::super::budget_tests::configure(&f.store, &f.agent.owner).await;
    super::super::super::budget_tests::raise_owner_limit(&f.store, 3).await;
    let race = Arc::new(RaceStore {
        inner: f.store.clone(),
        worker: f.worker.clone(),
        setup: f.source.receipt.envelope.command_id.clone(),
        gate: f.setup_send_gate.clone(),
        armed: AtomicBool::new(order != Order::UserWins),
        order,
        reserves: AtomicUsize::new(0),
        recovered: AtomicBool::new(false),
        first_request: Mutex::new(None),
        task: tokio::sync::Mutex::new(None),
    });
    race.gate
        .enabled
        .store(order != Order::UserWins, Ordering::SeqCst);
    let authority = Arc::new(Authority);
    let access = Arc::new(ResourceAccessService::new(
        f.store.clone(),
        authority.clone(),
    ));
    let service = AgentCommandService::new(race.clone(), access.clone(), authority);
    let router =
        layer1_public::responses::v2::router(layer1_public::responses::v2::ResponsesV2State::new(
            layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
            service.clone(),
            AgentReadService::new(f.store.clone(), Arc::new(NoResources))
                .with_resource_access(access),
        ));
    if order == Order::Pinned {
        let revision = f
            .store
            .get_agent(&f.agent.id)
            .await
            .unwrap()
            .unwrap()
            .revision;
        let result = service
            .admit(
                &f.owner,
                "fixture",
                CommandSubmissionSource::Api,
                CommandSubmission {
                    agent_id: f.agent.id.clone(),
                    command: AgentCommand::message("Owner follow-up"),
                    idempotency_key: "owner-after-ready".into(),
                    expected_agent_revision: Some(revision),
                    requested_model: None,
                },
            )
            .await;
        race.gate.release.notify_one();
        race.task.lock().await.take().unwrap().await.unwrap();
        assert!(result.is_err());
        assert_eq!(race.reserves.load(Ordering::SeqCst), 1);
        assert_eq!(
            f.store
                .agent_commands
                .count_documents(doc! {})
                .await
                .unwrap(),
            1
        );
        f.close().await;
        return;
    }
    let first = submit(&router, &f, false).await;
    // A later same-key replay is a separate public request.
    race.first_request.lock().unwrap().take();
    if matches!(
        order,
        Order::ConfirmedDuringRecovery
            | Order::LostCommitReply
            | Order::ReceiptUnavailable
            | Order::ReceiptCorrupt
    ) {
        assert!(race.recovered.load(Ordering::SeqCst), "{order:?}");
    }
    if order == Order::UserWins {
        f.worker.run_one(&race.setup).await.unwrap();
        f.worker.run_one(&race.setup).await.unwrap();
    } else {
        race.gate.release.notify_one();
        if let Some(task) = race.task.lock().await.take() {
            task.await.unwrap();
        }
    }
    if matches!(
        order,
        Order::Stop
            | Order::UnknownAbort
            | Order::AbortsExhausted
            | Order::ReceiptUnavailable
            | Order::ReceiptCorrupt
    ) {
        let status = first.status();
        // A successful Append is a live event stream with no bounded JSON body.
        assert!(!status.is_success(), "{order:?} unexpectedly admitted");
        let problem: serde_json::Value =
            serde_json::from_slice(&to_bytes(first.into_body(), 4096).await.unwrap()).unwrap();
        let reserve_count = race.reserves.load(Ordering::SeqCst);
        eprintln!(
            "{order:?}: {status}, problem={}, reserves={reserve_count}",
            problem["error"]["code"]
        );
        assert_eq!(
            reserve_count,
            if order == Order::AbortsExhausted {
                3
            } else {
                1
            }
        );
        assert_eq!(
            f.store
                .agent_commands
                .count_documents(doc! {})
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            f.store
                .model_budget
                .count_documents(doc! {"_id": {"$regex":"^command:"}})
                .await
                .unwrap(),
            0
        );
        match order {
            Order::UnknownAbort | Order::ReceiptUnavailable | Order::ReceiptCorrupt => {
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                assert_eq!(problem["error"]["code"], "response_unavailable");
            }
            Order::AbortsExhausted => {
                assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
                assert_eq!(problem["error"]["code"], "agent_command_admission_aborted");
            }
            Order::Stop => {
                assert_eq!(status, StatusCode::CONFLICT);
                assert_eq!(problem["error"]["code"], "agent_command_not_admissible");
            }
            _ => unreachable!(),
        }
        f.close().await;
        return;
    }
    assert_eq!(first.status(), StatusCode::OK, "{order:?}");
    assert_eq!(
        race.reserves.load(Ordering::SeqCst),
        match order {
            Order::UserWins => 1,
            Order::SecondAbort => 3,
            _ => 2,
        }
    );
    let command_id = AgentCommandId(first.headers()["x-cma-command-id"].to_str().unwrap().into());
    let response_id = first.headers()["x-cma-response-id"].clone();
    drop(first);
    let replay = submit(&router, &f, false).await;
    assert_eq!(replay.status(), StatusCode::OK);
    assert_eq!(replay.headers()["x-cma-command-id"], command_id.as_str());
    assert_eq!(replay.headers()["x-cma-response-id"], response_id);
    drop(replay);
    let receipt = submit(&router, &f, true).await;
    assert_eq!(receipt.status(), StatusCode::OK);
    let receipt: serde_json::Value =
        serde_json::from_slice(&to_bytes(receipt.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(receipt["receipt"]["command_id"], command_id.as_str());
    assert_eq!(
        receipt["receipt"]["response_id"],
        response_id.to_str().unwrap()
    );
    let budget = f
        .store
        .model_budget
        .find_one(doc! {"_id": format!("command:{}", command_id.as_str())})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        budget
            .get_document("record")
            .unwrap()
            .get_document("reservation")
            .unwrap()
            .get_i64("reserved_units")
            .unwrap() as u64,
        policy.turn_limit
    );
    assert_eq!(
        f.store
            .model_budget
            .count_documents(doc! {"_id": {"$regex":"^command:"}})
            .await
            .unwrap(),
        1
    );
    let accepted = f.store.get_command(&command_id).await.unwrap().unwrap();
    assert_eq!(accepted.receipt.agent_order, 2);
    assert_eq!(
        f.execution.check_queued(&accepted).await,
        CommandReadiness::WaitingForActiveTurn
    );
    f.worker.run_scheduled(&command_id).await.unwrap();
    assert_eq!(f.sends.load(Ordering::SeqCst), 1);
    assert_eq!(
        f.store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        2
    );
    assert_eq!(f.sends.load(Ordering::SeqCst), 1);
    let setup_turn = f
        .store
        .get_agent(&f.agent.id)
        .await
        .unwrap()
        .unwrap()
        .conversation
        .active_turn
        .unwrap();
    let mut assembly = AgentMessageAssembly::default();
    f.update(
        &mut assembly,
        ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
    )
    .await;
    f.worker.run_one(&command_id).await.unwrap();
    f.worker.run_one(&command_id).await.unwrap();
    assert_eq!(f.sends.load(Ordering::SeqCst), 2);
    let user_turn = f
        .store
        .get_agent(&f.agent.id)
        .await
        .unwrap()
        .unwrap()
        .conversation
        .active_turn
        .unwrap();
    assert!(user_turn > setup_turn);
    f.update(
        &mut assembly,
        ConversationUpdate::TurnEnded(PromptResponse::new(TurnStopReason::EndTurn)),
    )
    .await;
    f.store.reconcile_command(&command_id).await.unwrap();
    assert_eq!(
        f.store
            .get_command(&command_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentResponseStatus::Completed
    );
    f.close().await;
}
