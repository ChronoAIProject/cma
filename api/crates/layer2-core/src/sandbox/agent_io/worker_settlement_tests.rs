use super::*;

fn claimed(
    expired: bool,
) -> (
    Arc<ScriptedHarness>,
    Arc<AgentCommandWorker>,
    AdmittedAgentCommand,
    CommandClaim,
) {
    let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
    let worker = AgentCommandWorker::new(store.clone(), store.clone(), "worker".into()).unwrap();
    let mut state = store.state.lock().unwrap();
    let command = &mut state.command;
    command.receipt.envelope.command = AgentCommand::Interrupt;
    command.receipt.envelope.request_fingerprint = AgentCommand::Interrupt.fingerprint().unwrap();
    command.receipt.response_id = None;
    command.target_turn = Some(1);
    let now = SystemTime::now();
    command.receipt.admitted_at = rfc3339_at(now - secs(6));
    if expired {
        command.queue_deadline = rfc3339_at(now - secs(1));
    }
    let request = CommandClaimRequest {
        agent_id: command.receipt.envelope.agent_id.clone(),
        holder: "worker".into(),
        now: rfc3339_at(now - secs(3)),
        expires_at: rfc3339_at(now + secs(30)),
    };
    let claim = command.claim(&request, 1).unwrap();
    (store.clone(), worker, command.clone(), claim)
}

const RETRIES: [CommandAttempt; 2] = [CommandAttempt::Retry, CommandAttempt::RetryAttachment];

#[tokio::test]
async fn expired_unbound_retries_settle_once_without_releasing_the_claim() {
    for retry in RETRIES {
        let (store, worker, original, claim) = claimed(true);
        assert_eq!(
            worker.settle(&original, &claim, retry).await.unwrap(),
            Duration::ZERO
        );
        assert_eq!(store.state.lock().unwrap().releases, 0);
        worker.settle(&original, &claim, retry).await.unwrap();
        let state = store.state.lock().unwrap();
        assert_eq!((state.releases, state.reconciles), (0, 0));
        assert_eq!(state.command.status, AgentResponseStatus::Failed);
        assert_eq!(state.command.revision, original.revision + 1);
        assert_eq!(
            state.command.work.failure.as_ref().unwrap().code,
            CommandFailureCode::QueueTimeout
        );
        assert!(state.command.work.lease.is_none());
        assert!(state.command.work.dispatch.is_none());
    }
}

#[tokio::test]
async fn expired_retries_reconcile_a_dispatch_recovered_after_an_unknown_commit() {
    for retry in RETRIES {
        let (store, worker, original, claim) = claimed(true);
        store.state.lock().unwrap().read_unavailable = true;
        assert_eq!(
            worker.settle(&original, &claim, retry).await,
            Err(CommandLedgerError::Unavailable)
        );
        {
            let mut state = store.state.lock().unwrap();
            assert_eq!(state.command, original);
            state.read_unavailable = false;
            state.command.status = AgentResponseStatus::InProgress;
            state.command.revision += 1;
            state.command.work.dispatch = Some(CommandDispatch {
                claim: claim.clone(),
                operation_sequence: 1,
                turn_sequence: 1,
                runtime_generation: 1,
                fenced_at: rfc3339_at(SystemTime::now() - secs(2)),
                delivery: AgentOperationDelivery::DispatchFenced,
            });
        }
        worker.settle(&original, &claim, retry).await.unwrap();
        let state = store.state.lock().unwrap();
        assert_eq!((state.releases, state.reconciles), (0, 1));
        assert!(state.command.work.failure.is_none());
        assert!(state.command.work.dispatch.is_some());
    }
}

#[tokio::test]
async fn live_retries_still_release_with_their_original_pacing() {
    for retry in RETRIES {
        let (store, worker, original, claim) = claimed(false);
        let delay = worker.settle(&original, &claim, retry).await.unwrap();
        assert_eq!(delay.is_zero(), retry == CommandAttempt::Retry);
        let state = store.state.lock().unwrap();
        assert_eq!(state.releases, 1);
        assert_eq!(state.command.status, AgentResponseStatus::Queued);
        assert!(state.command.work.lease.is_none());
    }
}

#[tokio::test]
async fn expired_retries_preserve_successor_claims_before_or_after_readback() {
    for retry in RETRIES {
        for after_read in [false, true] {
            let (store, worker, original, claim) = claimed(true);
            let mut successor = original.clone();
            let replacement = &mut successor.work.lease.as_mut().unwrap().claim;
            replacement.holder = "successor".into();
            replacement.fence += 1;
            successor.revision += 1;
            if after_read {
                store.state.lock().unwrap().handoff_after_read = Some(successor.clone());
            } else {
                store.state.lock().unwrap().command = successor.clone();
            }
            assert_eq!(
                worker.settle(&original, &claim, retry).await,
                Err(CommandLedgerError::StaleClaim)
            );
            let state = store.state.lock().unwrap();
            assert_eq!(state.command, successor);
            assert_eq!((state.releases, state.reconciles), (0, 0));
        }
    }
}
