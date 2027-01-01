use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use super::*;
use layer2_core::ids::AgentCommandId;

struct BudgetObservation {
    inner: Arc<InMemorySandboxStore>,
    inspected: Mutex<Option<TargetedControlReservation>>,
    direct: bool,
}

#[async_trait]
impl AgentCommandStore for BudgetObservation {
    async fn inspect_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<TargetedControlInspection, CommandLedgerError> {
        assert!(
            !self.direct,
            "an exact interrupt needs no separate transaction"
        );
        let deadline = request.retry_deadline.expect("public request has a budget");
        assert_eq!(
            deadline - tokio::time::Instant::now(),
            Duration::from_secs(5)
        );
        let result = self.inner.inspect_targeted_control(request.clone()).await?;
        *self.inspected.lock().unwrap() = Some(request);
        // Spend four seconds in the inspection phase. The reservation phase
        // must inherit one remaining second, not receive a fresh five seconds.
        tokio::time::advance(Duration::from_secs(4)).await;
        Ok(result)
    }

    async fn reserve_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<AdmittedTargetedControl, CommandLedgerError> {
        if self.direct {
            assert_eq!(
                request.retry_deadline.unwrap() - tokio::time::Instant::now(),
                Duration::from_secs(5)
            );
            return self.inner.reserve_targeted_control(request).await;
        }
        let inspected = self.inspected.lock().unwrap().take().unwrap();
        assert_eq!(request.retry_deadline, inspected.retry_deadline);
        assert_eq!(
            request.retry_deadline.unwrap() - tokio::time::Instant::now(),
            Duration::from_secs(1)
        );
        assert_eq!(
            request.command.authority_deadline,
            inspected.command.authority_deadline
        );
        assert_eq!(request.fingerprint(), inspected.fingerprint());
        assert_eq!(request.command.key_sha256, inspected.command.key_sha256);
        assert_eq!(request.target, inspected.target);
        self.inner.reserve_targeted_control(request).await
    }

    async fn reserve_interrupting_message(
        &self,
        request: InterruptingMessageReservation,
    ) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
        assert!(self.direct);
        assert_eq!(
            request.control.retry_deadline.unwrap() - tokio::time::Instant::now(),
            Duration::from_secs(5)
        );
        self.inner.reserve_interrupting_message(request).await
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.inner.reserve_command(request).await
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_command(id).await
    }

    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        assert!(!self.direct, "the transaction reads the exact response");
        self.inner.get_response_command(id).await
    }
}

#[tokio::test(start_paused = true)]
async fn public_control_shares_retry_budget_across_inspection_and_reservation() {
    let (store, _, authority, mut submission) = fixture().await;
    submission.command = AgentCommand::Steer {
        input: AgentInput::text("continue"),
    };
    let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
    let observed = Arc::new(BudgetObservation {
        inner: store,
        inspected: Mutex::new(None),
        direct: false,
    });
    let service = AgentCommandService::new(observed.clone(), access, authority);
    let accepted = service
        .admit_response_control(
            &context("owner"),
            "selected-credential",
            CommandSubmissionSource::Api,
            submission.clone(),
        )
        .await
        .unwrap();
    assert_eq!(accepted.target, submission.target);
    assert!(observed.inspected.lock().unwrap().is_none());
}

#[tokio::test(start_paused = true)]
async fn exact_interrupts_reserve_once_without_separate_inspection_or_source_reads() {
    for paired in [false, true] {
        let (store, _, authority, submission) = fixture().await;
        let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
        let observed = Arc::new(BudgetObservation {
            inner: store.clone(),
            inspected: Mutex::new(None),
            direct: true,
        });
        let service = AgentCommandService::new(observed, access, authority);
        let caller = context("owner");
        let submit = async |request: TargetedControlSubmission| {
            let source = CommandSubmissionSource::Api;
            if paired {
                let message = InterruptingMessageSubmission {
                    agent_id: request.agent_id,
                    target: request.target,
                    expected_agent_revision: request.expected_agent_revision,
                    text: "Replacement".into(),
                    idempotency_key: request.idempotency_key,
                };
                return Box::pin(service.interrupt_with_message(
                    &caller,
                    "selected-credential",
                    source,
                    message,
                ))
                .await
                .map(|accepted| accepted.control);
            }
            Box::pin(service.admit_response_control(
                &caller,
                "selected-credential",
                source,
                request,
            ))
            .await
            .map(|accepted| accepted.control)
        };
        let mut wrong = submission.clone();
        wrong.target.response_id = layer2_core::ids::AgentResponseId::generate();
        assert!(matches!(
            submit(wrong).await,
            Err(TargetedControlError::Admission(
                CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
            ))
        ));
        let accepted = submit(submission.clone()).await.unwrap();
        assert_eq!(submit(submission).await.unwrap(), accepted);
        assert_eq!(
            store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap()
                .items
                .len(),
            if paired { 3 } else { 2 }
        );
    }
}
