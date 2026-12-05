use super::*;

#[tokio::test]
async fn cancelled_funding_attempt_recovers_without_new_key() {
    let (store, access, authority, _) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let ledger = Arc::new(Ledger::default());
    let payer = payer(credential(CredentialSource::Managed));
    ledger.lock().unwrap().add(&payer, 5);
    let gateway = gateway(false);
    let funding = AgentTurnFunding::new(ledger.clone(), gateway.clone());
    let entered = Arc::new(Notify::new());
    let interrupted = AdmissionStore::new(
        store.clone(),
        FirstWrite::Delay {
            entered: entered.clone(),
            proceed: Arc::new(Notify::new()),
            definite_refusal: false,
        },
    );
    let access = Arc::new(access);
    let first = AgentCommandService::new(interrupted, access.clone(), authority.clone())
        .with_model_credit_required(true)
        .with_model_funding(Some(funding.clone()));
    let retry = AgentCommandService::new(store.clone(), access, authority)
        .with_model_credit_required(true)
        .with_model_funding(Some(funding.clone()));
    let submit = |commands: Arc<AgentCommandService>| async move {
        commands
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("cancelled-original"),
            )
            .await
    };
    let original = tokio::spawn(submit(first));
    tokio::time::timeout(Duration::from_secs(1), entered.notified())
        .await
        .unwrap();
    original.abort();
    assert!(original.await.unwrap_err().is_cancelled());
    let pending = funding
        .pending_commands(&PageRequest::default())
        .await
        .unwrap();
    assert_eq!(pending.items.len(), 1);
    assert!(store
        .get_command(&pending.items[0])
        .await
        .unwrap()
        .is_none());
    let successor =
        AgentCommandWorker::new(store.clone(), Arc::new(NoRedispatch), "successor".into())
            .unwrap()
            .with_model_funding(Some(funding));
    for _ in 0..3 {
        assert!(!successor
            .run_scheduled(&pending.items[0])
            .await
            .unwrap()
            .is_zero());
    }
    assert_eq!(*ledger.lock().unwrap().available(&payer), 0);
    assert_eq!(gateway.calls.load(Ordering::SeqCst), 0);
    let recovered = submit(retry).await;
    assert!(recovered.is_ok(), "original writer is gone, reservation exists and no command was admitted; exact retry must recover: {recovered:?}");
}

#[tokio::test]
async fn funding_lost_reservation_reply_reconciles_the_original_phase() {
    let (store, access, authority, _) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let ledger = Arc::new(Ledger::default());
    let payer = payer(credential(CredentialSource::Managed));
    ledger.lock().unwrap().add(&payer, 5);
    ledger.lock().unwrap().lose_reserve_reply = true;
    let gateway = gateway(false);
    let funding = AgentTurnFunding::new(ledger.clone(), gateway.clone());
    let commands = AgentCommandService::new(store.clone(), Arc::new(access), authority)
        .with_model_credit_required(true)
        .with_model_funding(Some(funding.clone()));
    let caller = context("owner");
    let admit = || {
        commands.admit(
            &caller,
            "selected-credential",
            CommandSubmissionSource::Api,
            submission("lost-reservation"),
        )
    };
    assert!(matches!(
        admit().await,
        Err(CommandAdmissionError::Input(
            AgentOperationError::ModelFunding(FundingError::ReconciliationRequired)
        ))
    ));
    let page = PageRequest::default();
    let original = funding.pending_commands(&page).await.unwrap().items;
    assert_eq!(original.len(), 1);
    ledger.lock().unwrap().read_unavailable = true;
    assert!(matches!(
        admit().await,
        Err(CommandAdmissionError::Input(
            AgentOperationError::ModelFunding(FundingError::ReconciliationRequired)
        ))
    ));
    ledger.lock().unwrap().read_unavailable = false;
    assert!(store
        .command_work_page(&page)
        .await
        .unwrap()
        .items
        .is_empty());
    let accepted = admit().await.unwrap();
    assert_eq!(accepted.receipt.command_id, original[0]);
    assert_eq!(admit().await.unwrap().receipt, accepted.receipt);
    assert_eq!(
        funding.pending_commands(&page).await.unwrap().items,
        original
    );
    assert_eq!(*ledger.lock().unwrap().available(&payer), 0);
    assert_eq!(gateway.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn funding_cancelled_acknowledgement_recovers_the_committed_receipt() {
    let (store, access, authority, _) = execution_fixture(MAX_MEMBERSHIP_AGE).await;
    let ledger = Arc::new(Ledger::default());
    let payer = payer(credential(CredentialSource::Managed));
    ledger.lock().unwrap().add(&payer, 5);
    let gateway = gateway(false);
    let funding = AgentTurnFunding::new(ledger.clone(), gateway.clone());
    let committed = Arc::new(Notify::new());
    let interrupted =
        AdmissionStore::new(store.clone(), FirstWrite::CommitThenWait(committed.clone()));
    let access = Arc::new(access);
    let first = AgentCommandService::new(interrupted, access.clone(), authority.clone())
        .with_model_credit_required(true)
        .with_model_funding(Some(funding.clone()));
    let submit = |commands: Arc<AgentCommandService>| async move {
        commands
            .admit(
                &context("owner"),
                "selected-credential",
                CommandSubmissionSource::Api,
                submission("cancelled-reply"),
            )
            .await
    };
    let task = tokio::spawn(submit(first));
    tokio::time::timeout(Duration::from_secs(1), committed.notified())
        .await
        .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let pending = funding
        .pending_commands(&PageRequest::default())
        .await
        .unwrap()
        .items;
    assert_eq!(pending.len(), 1);
    let original = store.get_command(&pending[0]).await.unwrap().unwrap();
    gateway.selection_unavailable.store(true, Ordering::SeqCst);
    let retry = AgentCommandService::new(store.clone(), access, authority)
        .with_model_credit_required(true)
        .with_model_funding(Some(funding));
    let recovered = submit(retry).await.unwrap();
    assert_eq!(
        recovered.receipt.command_id,
        original.receipt.envelope.command_id
    );
    assert_eq!(recovered.receipt.response_id, original.receipt.response_id);
    assert_eq!(recovered.receipt.agent_order, original.receipt.agent_order);
    assert_eq!(*ledger.lock().unwrap().available(&payer), 0);
    assert_eq!(gateway.calls.load(Ordering::SeqCst), 0);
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
