use cma_core_store::agent_command_worker_store::AgentCommandWorkerStore as _;
use super::*;
use layer2_core::ids::AgentCommandId;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Race {
    Committed,
    Uncommitted,
    Successor,
    Recreated,
    Expired,
    Output,
}

struct AdvanceOnReserve {
    inner: Arc<InMemorySandboxStore>,
    race: Race,
    original: Mutex<Option<TargetedControlReservation>>,
    inspections: AtomicUsize,
    reservations: AtomicUsize,
}

impl AdvanceOnReserve {
    fn check_recovery(&self, request: &TargetedControlReservation) {
        let original = self.original.lock().unwrap();
        let original = original.as_ref().unwrap();
        assert_eq!(
            request.observed_agent_revision,
            original.observed_agent_revision + 1
        );
        assert_eq!(
            request.command.expected_agent_revision,
            original.command.expected_agent_revision
        );
        assert_eq!(request.target, original.target);
        assert_eq!(request.command.key_sha256, original.command.key_sha256);
        assert_eq!(request.fingerprint(), original.fingerprint());
        assert_eq!(
            request.command.authority_deadline,
            original.command.authority_deadline
        );
        assert_eq!(request.retry_deadline, original.retry_deadline);
        assert_eq!(
            request.retry_deadline.unwrap() - tokio::time::Instant::now(),
            Duration::from_secs(1)
        );
    }
}

#[async_trait]
impl AgentCommandStore for AdvanceOnReserve {
    async fn inspect_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<TargetedControlInspection, CommandLedgerError> {
        assert_eq!(self.inspections.fetch_add(1, Ordering::SeqCst), 0);
        self.check_recovery(&request);
        if self.race == Race::Output {
            // Model a store that can prove contiguous output. The memory
            // store alone can only prove the submitted revision is stale.
            return Ok(TargetedControlInspection::MissingAfterOutputAdvance);
        }
        self.inner.inspect_targeted_control(request).await
    }

    async fn reserve_targeted_control(
        &self,
        request: TargetedControlReservation,
    ) -> Result<AdmittedTargetedControl, CommandLedgerError> {
        if self.reservations.fetch_add(1, Ordering::SeqCst) != 0 {
            assert_eq!(self.race, Race::Output);
            self.check_recovery(&request);
            return Err(CommandLedgerError::Conflict);
        }
        if self.race == Race::Committed {
            self.inner.reserve_targeted_control(request.clone()).await?;
        }
        let mut agent = self
            .inner
            .get_agent(&request.command.envelope.agent_id)
            .await
            .unwrap()
            .unwrap();
        let previous = agent.revision;
        agent.revision += 1;
        match self.race {
            Race::Successor => {
                agent.conversation.active_turn = Some(request.target.turn_sequence + 1)
            }
            Race::Recreated => agent.created_at = "2099-08-05T00:00:00Z".into(),
            _ => {}
        }
        self.inner.save_agent(previous, agent).await.unwrap();
        *self.original.lock().unwrap() = Some(request);
        tokio::time::advance(Duration::from_secs(if self.race == Race::Expired {
            5
        } else {
            4
        }))
        .await;
        Err(CommandLedgerError::Conflict)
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
        self.inner.get_response_command(id).await
    }
}

#[tokio::test(start_paused = true)]
async fn stop_recovers_only_the_original_intent_after_an_admission_race() {
    for race in [
        Race::Committed,
        Race::Uncommitted,
        Race::Successor,
        Race::Recreated,
        Race::Expired,
        Race::Output,
    ] {
        let (store, service, authority, submission) = fixture().await;
        let access = Arc::new(ResourceAccessService::new(store.clone(), authority.clone()));
        let observed = Arc::new(AdvanceOnReserve {
            inner: store.clone(),
            race,
            original: Mutex::new(None),
            inspections: AtomicUsize::new(0),
            reservations: AtomicUsize::new(0),
        });
        let guarded = AgentCommandService::new(observed.clone(), access, authority);
        let caller = context("owner");
        let submit = async |service: &AgentCommandService| {
            Box::pin(service.admit_response_control(
                &caller,
                "selected-credential",
                CommandSubmissionSource::Api,
                submission.clone(),
            ))
            .await
        };
        let result = submit(&guarded).await;
        match race {
            Race::Committed => assert_eq!(result.unwrap(), submit(&service).await.unwrap()),
            Race::Uncommitted | Race::Successor => assert!(
                matches!(result, Err(TargetedControlError::NotAdmitted)),
                "{race:?}: {result:?}"
            ),
            Race::Recreated => assert!(
                matches!(
                    result,
                    Err(TargetedControlError::Admission(
                        CommandAdmissionError::Ledger(CommandLedgerError::NotFound)
                    ))
                ),
                "{race:?}: {result:?}"
            ),
            Race::Expired | Race::Output => assert!(
                matches!(
                    result,
                    Err(TargetedControlError::Admission(
                        CommandAdmissionError::Ledger(CommandLedgerError::Conflict)
                    ))
                ),
                "{race:?}: {result:?}"
            ),
        }
        assert_eq!(
            observed.inspections.load(Ordering::SeqCst),
            usize::from(!matches!(race, Race::Recreated | Race::Expired)),
            "{race:?}"
        );
        assert_eq!(
            observed.reservations.load(Ordering::SeqCst),
            1 + usize::from(race == Race::Output),
            "{race:?}"
        );
        assert_eq!(
            store
                .command_work_page(&PageRequest::default())
                .await
                .unwrap()
                .items
                .len(),
            1 + usize::from(race == Race::Committed),
            "{race:?}"
        );
    }
}
