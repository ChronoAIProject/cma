use super::*;
use layer2_core::ids::AgentCommandId;
use tokio::time::Instant;

struct ReceiptRead {
    inner: Arc<InMemorySandboxStore>,
    entered: Notify,
    release: Notify,
    error: bool,
}

#[async_trait]
impl AgentCommandStore for ReceiptRead {
    async fn read_control_receipt(
        &self,
        scope: &str,
        key: &str,
    ) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
        let value = self.inner.read_control_receipt(scope, key).await;
        self.entered.notify_one();
        self.release.notified().await;
        if self.error {
            Err(CommandLedgerError::Unavailable)
        } else {
            value
        }
    }

    async fn reserve_command(
        &self,
        _: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        panic!("receipt observation must not reserve a command");
    }

    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_command(id).await
    }

    async fn get_response_command(
        &self,
        _: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        panic!("source validation must use the immutable command binding");
    }
}

#[tokio::test]
async fn control_receipt_lookup_rechecks_owner_and_revocation() {
    let (inner, admission, authority, intent) = fixture().await;
    let caller = context("owner");
    let accepted = admission
        .admit_targeted_control(
            &caller,
            "selected-credential",
            CommandSubmissionSource::Api,
            intent.clone(),
        )
        .await
        .unwrap();
    let store = Arc::new(ReceiptRead {
        inner: inner.clone(),
        entered: Notify::new(),
        release: Notify::new(),
        error: false,
    });
    let service = AgentCommandService::new(
        store.clone(),
        Arc::new(ResourceAccessService::new(inner.clone(), authority.clone())),
        authority.clone(),
    );
    let end = Instant::now() + Duration::from_secs(2);
    let mut other_actor = caller.clone();
    other_actor.actor = AgentActor::Human {
        subject: caller.caller.subject.clone(),
    };
    if other_actor.actor == caller.actor {
        other_actor.actor = AgentActor::Api {
            subject: caller.caller.subject.clone(),
            delegation_id: None,
        };
    }
    assert_ne!(other_actor.actor, caller.actor);
    let reader = crate::TargetedControlReceiptReader::new(&service);
    let (result, ()) = tokio::join!(
        reader.observe_control_receipt(&other_actor, "selected-credential", intent.clone(), end),
        async {
            store.entered.notified().await;
            store.release.notify_one();
        },
    );
    assert!(matches!(
        result,
        Err(CommandAdmissionError::Ledger(CommandLedgerError::NotFound))
    ));

    let (result, ()) = tokio::join!(
        reader.observe_control_receipt(&caller, "selected-credential", intent.clone(), end),
        async {
            store.entered.notified().await;
            *authority.answer.lock().unwrap() = Err(CommandAuthorizationError::Revoked);
            store.release.notify_one();
        },
    );
    assert!(matches!(
        result,
        Err(CommandAdmissionError::Authority(
            CommandAuthorizationError::Revoked
        ))
    ));
    let still_saved = inner
        .get_command(&accepted.control.receipt.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(still_saved.status, AgentResponseStatus::Queued);
}

#[tokio::test(start_paused = true)]
async fn control_receipt_lookup_hanging_read_obeys_shared_deadline() {
    let (inner, _, authority, intent) = fixture().await;
    let caller = context("owner");
    for error in [false, true] {
        let store = Arc::new(ReceiptRead {
            inner: inner.clone(),
            entered: Notify::new(),
            release: Notify::new(),
            error,
        });
        let service = AgentCommandService::new(
            store.clone(),
            Arc::new(ResourceAccessService::new(inner.clone(), authority.clone())),
            authority.clone(),
        );
        let reader = crate::TargetedControlReceiptReader::new(&service);
        let start = Instant::now();
        let end = start + Duration::from_secs(2);
        let result = reader
            .observe_control_receipt(&caller, "selected-credential", intent.clone(), end)
            .await;
        assert_eq!(Instant::now(), end);
        assert!(matches!(
            result,
            Err(CommandAdmissionError::Ledger(
                CommandLedgerError::Unavailable
            ))
        ));
        store.release.notify_one();
        let result = reader
            .observe_control_receipt(
                &caller,
                "selected-credential",
                intent.clone(),
                Instant::now() + Duration::from_secs(2),
            )
            .await;
        if error {
            assert!(matches!(
                result,
                Err(CommandAdmissionError::Ledger(
                    CommandLedgerError::Unavailable
                ))
            ));
        } else {
            assert_eq!(result.unwrap(), None);
        }
    }
}
