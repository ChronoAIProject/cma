use crate::sandbox::agent_io::AgentCommandPolicy as _;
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
async fn interrupt_pickup_reauthorizes_without_rereading_and_cannot_dispatch_twice() {
    let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, Some(Duration::ZERO));
    let worker = AgentCommandWorker::new(store.clone(), store.clone(), "worker".into()).unwrap();
    let candidate = {
        let mut state = store.state.lock().unwrap();
        state.read_unavailable = true;
        let command = &mut state.command;
        command.receipt.envelope.command = AgentCommand::Interrupt;
        command.receipt.envelope.request_fingerprint =
            AgentCommand::Interrupt.fingerprint().unwrap();
        command.receipt.response_id = None;
        command.target_turn = Some(1);
        command.clone()
    };
    let id = store.command_id();
    assert_eq!(
        worker.run_scheduled(&id).await,
        Err(CommandLedgerError::Unavailable)
    );
    let candidate = InterruptPickup {
        lane: CommandLane {
            last_order: candidate.receipt.agent_order,
            ..Default::default()
        },
        command: candidate,
    };
    let mut expired = candidate.clone();
    expired.command.queue_deadline = expired.command.receipt.admitted_at.clone();
    let mut held = candidate.clone();
    let now = SystemTime::now();
    let request = CommandClaimRequest {
        agent_id: held.command.receipt.envelope.agent_id.clone(),
        holder: "other".into(),
        now: rfc3339_at(now),
        expires_at: rfc3339_at(now + secs(30)),
    };
    held.command.claim(&request, 1).unwrap();
    for ineligible in [expired, held] {
        assert_eq!(
            worker.run_with_pickup(&id, Some(Box::new(ineligible))).await,
            Err(CommandLedgerError::Unavailable)
        );
        assert_eq!(store.state.lock().unwrap().checked, 0);
    }
    // Settlement must still read the authoritative result after execution.
    assert_eq!(
        worker
            .run_with_pickup(&id, Some(Box::new(candidate.clone())))
            .await,
        Err(CommandLedgerError::Unavailable)
    );
    {
        let mut state = store.state.lock().unwrap();
        assert_eq!(state.checked, 1);
        assert_eq!(state.started, 1);
        state.read_unavailable = false;
    }
    worker
        .run_with_pickup(&id, Some(Box::new(candidate)))
        .await
        .unwrap();
    assert_eq!(store.state.lock().unwrap().started, 1);
}

#[tokio::test(start_paused = true)]
async fn blocked_adoption_skips_new_authorization_but_keeps_the_local_owner_runnable() {
    use crate::agent_ownership::{
        test_support::MemoryOwnershipStore, MaintenancePolicy, MaintenanceStep, Member,
        OwnershipCoordinator, PROTOCOL_VERSION,
    };
    for interrupt in [true, false] {
        for local in [false, true] {
            let ledger =
                ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, Some(Duration::ZERO));
            let agent = {
                let mut state = ledger.state.lock().unwrap();
                let command = &mut state.command;
                if interrupt {
                    command.receipt.envelope.command = AgentCommand::Interrupt;
                    command.receipt.envelope.request_fingerprint =
                        AgentCommand::Interrupt.fingerprint().unwrap();
                    command.receipt.response_id = None;
                    command.target_turn = Some(1);
                    command.queue_deadline = rfc3339_at(SystemTime::now() + secs(5));
                }
                command.receipt.envelope.agent_id.clone()
            };
            let leases = Arc::new(MemoryOwnershipStore::at_fixed_time(1));
            let owner = OwnershipCoordinator::register_with_policy(
                leases.clone(),
                Member {
                    instance_id: "owner".into(),
                    protocol: PROTOCOL_VERSION,
                    relay_address: "http://owner.invalid".into(),
                    expires_at_ms: 30_000,
                    draining: false,
                    owned_agents: 0,
                    max_owned_agents: 10,
                },
                false,
                MaintenancePolicy::ContainFailures,
            )
            .await
            .unwrap();
            if local {
                owner.acquire(&agent).await.unwrap().unwrap();
            }
            leases.partition(true);
            let MaintenanceStep::RetryAt(recheck) = owner.maintain_step().await.unwrap() else {
                panic!("a temporary partition must leave the last membership in force");
            };
            let worker = AgentCommandWorker::new(ledger.clone(), ledger.clone(), "worker".into())
                .unwrap()
                .with_ownership(Some(owner.clone()));
            let delay = worker.run_scheduled(&ledger.command_id()).await.unwrap();
            {
                let state = ledger.state.lock().unwrap();
                assert_eq!(state.checked, usize::from(local));
                assert_eq!(state.started, usize::from(local));
            }
            assert_eq!(delay.is_zero(), local);
            if !local {
                leases.partition(false);
                tokio::time::sleep_until(recheck).await;
                assert!(matches!(
                    owner.maintain_step().await.unwrap(),
                    MaintenanceStep::Confirmed { .. }
                ));
                worker.run_scheduled(&ledger.command_id()).await.unwrap();
                let state = ledger.state.lock().unwrap();
                assert_eq!((state.checked, state.started), (1, 1));
            }
        }
    }
}

#[tokio::test]
async fn changed_receipt_and_changed_inline_row_cannot_publish_a_refusal() {
    let (store, worker, original, claim) = claimed(false);
    let mut changed = original.clone();
    changed.receipt.event_cursor += 1;
    changed.validate().unwrap();
    store.state.lock().unwrap().command = changed.clone();
    let reject = CommandAttempt::Reject(CommandFailureCode::ExecutionFailed);
    assert_eq!(
        worker.settle(&original, Some(&claim), reject).await,
        Err(CommandLedgerError::Corrupt)
    );
    assert_eq!(store.state.lock().unwrap().command, changed);

    let mut changed = original.clone();
    changed.receipt.envelope.correlation_id.push('x');
    changed.validate().unwrap();
    store.state.lock().unwrap().command = changed.clone();
    assert_eq!(
        worker.settle(&original, Some(&claim), reject).await,
        Err(CommandLedgerError::Corrupt)
    );
    assert_eq!(store.state.lock().unwrap().command, changed);

    let mut changed = original.clone();
    changed.work.lease.as_mut().unwrap().expires_at = rfc3339_at(SystemTime::now() + secs(45));
    changed.validate().unwrap();
    store.state.lock().unwrap().command = changed.clone();
    assert_eq!(worker.settle(&original, None, reject).await, Ok(Duration::ZERO));
    assert_eq!(store.state.lock().unwrap().command, changed);

    let mut changed = original.clone();
    changed.revision += 1;
    changed.validate().unwrap();
    store.state.lock().unwrap().command = changed.clone();
    assert_eq!(worker.settle(&original, None, reject).await, Ok(Duration::ZERO));
    let state = store.state.lock().unwrap();
    assert_eq!(state.command, changed);
    assert_eq!((state.releases, state.reconciles), (0, 0));
}

#[tokio::test]
async fn expired_stop_settles_in_the_same_attempt_and_preserves_a_newer_claim() {
    for handoff in [None, Some(false), Some(true)] {
        let (store, worker, mut original, claim) = claimed(true);
        original.work.lease.as_mut().unwrap().expires_at = original.queue_deadline.clone();
        store.state.lock().unwrap().command = original.clone();
        let mut successor = original.clone();
        if let Some(after_read) = handoff {
            let replacement = &mut successor.work.lease.as_mut().unwrap().claim;
            replacement.holder = "successor".into();
            replacement.fence += 1;
            successor.revision += 1;
            if after_read {
                store.state.lock().unwrap().handoff_after_read = Some(successor.clone());
            } else {
                store.state.lock().unwrap().command = successor.clone();
            }
        }
        let outcome = worker
            .settle(&original, Some(&claim), CommandAttempt::Retry)
            .await;
        let state = store.state.lock().unwrap();
        assert_eq!((state.releases, state.reconciles), (0, 0));
        if handoff.is_some() {
            assert_eq!(outcome, Err(CommandLedgerError::StaleClaim));
            assert_eq!(state.command, successor);
        } else {
            assert_eq!(outcome, Ok(Duration::ZERO));
            assert_eq!(state.command.status, AgentResponseStatus::Failed);
            assert_eq!(state.command.revision, original.revision + 1);
            assert_eq!(
                state.command.work.failure.as_ref().unwrap().code,
                CommandFailureCode::QueueTimeout
            );
        }
    }
}

#[tokio::test]
async fn abandoned_unbound_interrupt_cannot_hold_the_lane_beyond_its_queue_deadline() {
    let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
    let worker = AgentCommandWorker::new(store.clone(), store.clone(), "worker".into()).unwrap();
    let id = store.command_id();
    let deadline = rfc3339_at(SystemTime::now() + secs(5));
    {
        let mut state = store.state.lock().unwrap();
        let command = &mut state.command;
        command.receipt.envelope.command = AgentCommand::Interrupt;
        command.receipt.envelope.request_fingerprint =
            AgentCommand::Interrupt.fingerprint().unwrap();
        command.receipt.response_id = None;
        command.target_turn = Some(1);
        command.queue_deadline = deadline.clone();
    }
    let task = tokio::spawn(async move { worker.run_scheduled(&id).await });
    tokio::time::timeout(secs(1), async {
        while store.state.lock().unwrap().started == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    let state = store.state.lock().unwrap();
    let command = &state.command;
    assert!(command.work.dispatch.is_none());
    assert_eq!(command.queue_deadline, deadline);
    assert!(command.awaiting_claim(&deadline));
    assert_eq!(command.work.lease.as_ref().unwrap().expires_at, deadline);
}

#[tokio::test]
async fn released_append_awaits_attachment_publication_with_a_bounded_fallback() {
    let store = ScriptedHarness::new(Duration::ZERO, [], RenewOutcome::Ok, None);
    let worker = AgentCommandWorker::new(store.clone(), store.clone(), "worker".into()).unwrap();
    let (original, claim) = {
        let mut state = store.state.lock().unwrap();
        let command = &mut state.command;
        let now = SystemTime::now();
        let request = CommandClaimRequest {
            agent_id: command.receipt.envelope.agent_id.clone(),
            holder: "worker".into(),
            now: rfc3339_at(now),
            expires_at: rfc3339_at(now + secs(30)),
        };
        let claim = command.claim(&request, 1).unwrap();
        (command.clone(), claim)
    };
    let delay = worker
        .settle(&original, Some(&claim), CommandAttempt::RetryAttachment)
        .await
        .unwrap();
    let state = store.state.lock().unwrap();
    assert_eq!(state.releases, 1);
    assert_eq!(state.command.status, AgentResponseStatus::Queued);
    assert!(state.command.work.lease.is_none());
    assert_eq!(state.command.queue_deadline, original.queue_deadline);
    assert_eq!(delay, secs(5));
}

#[tokio::test]
async fn expired_unbound_retries_settle_once_without_releasing_the_claim() {
    for retry in RETRIES {
        let (store, worker, original, claim) = claimed(true);
        assert_eq!(
            worker.settle(&original, Some(&claim), retry).await.unwrap(),
            Duration::ZERO
        );
        assert_eq!(store.state.lock().unwrap().releases, 0);
        worker.settle(&original, Some(&claim), retry).await.unwrap();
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
            worker.settle(&original, Some(&claim), retry).await,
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
        worker.settle(&original, Some(&claim), retry).await.unwrap();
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
        let delay = worker.settle(&original, Some(&claim), retry).await.unwrap();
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
                worker.settle(&original, Some(&claim), retry).await,
                Err(CommandLedgerError::StaleClaim)
            );
            let state = store.state.lock().unwrap();
            assert_eq!(state.command, successor);
            assert_eq!((state.releases, state.reconciles), (0, 0));
        }
    }
}
