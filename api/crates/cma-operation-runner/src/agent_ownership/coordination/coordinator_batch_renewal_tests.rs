use super::super::renewal::BEFORE_RENEWAL_DEADLINE;
use super::support::{BatchReply, RenewalEvent, SHORT_MEMBER_LEASE_MS};
use super::*;
use std::cell::Cell;

#[tokio::test(start_paused = true)]
async fn fresh_batches_check_every_owner_each_tick_without_rewriting_live_leases() {
    let fixture =
        Fixture::with_batch_policy(12, true, true, MaintenancePolicy::ContainFailures).await;
    let original = fixture.owners[0].established_deadline();
    let leases = fixture.leases().await;
    let ids: Vec<_> = leases.iter().map(|l| l.token.agent_id.clone()).collect();
    let period = crate::agent_ownership::coordination::HEARTBEAT_INTERVAL_MS;
    let ticks = crate::agent_ownership::coordination::DEFAULT_LEASE_MS / period;
    for _ in 0..ticks {
        tokio::time::advance(Duration::from_millis(period)).await;
        fixture.manager.maintain_step().await.unwrap();
        assert!(fixture.owners.iter().all(|owner| owner.is_current()));
    }
    assert!(fixture.owners[0].established_deadline() > original);
    let events = fixture.store.batch_events.lock().unwrap();
    assert_eq!(events.len(), 2 * ticks as usize);
    let mut writes = 0;
    for tick in events.chunks_exact(2) {
        assert_eq!(tick[0], RenewalEvent::Heartbeat);
        match &tick[1] {
            RenewalEvent::Batch(batch) => {
                assert_eq!(batch, &ids);
                writes += 1;
            }
            RenewalEvent::Observe(batch) => assert_eq!(batch, &ids),
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(writes, 1, "wrote {writes} batches in {ticks} ticks");
}

#[tokio::test(start_paused = true)]
async fn fresh_batches_retire_only_the_replaced_epoch_without_extending_peers() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    let replaced = &fixture.owners[0].token;
    let peer = &fixture.owners[1];
    let deadline = peer.established_deadline();
    let old_peer = fixture.leases().await.pop().unwrap();
    fixture.store.release(replaced).await.unwrap();
    let replacement = fixture
        .store
        .acquire(&replaced.agent_id, &replaced.instance_id)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(replacement.token.epoch, replaced.epoch);
    tokio::time::advance(Duration::from_secs(1)).await;
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.manager.is_ready());
    assert!(fixture.owners[0].receiver_cancelled());
    assert_eq!(peer.established_deadline(), deadline);
    assert_eq!(fixture.leases().await, [replacement, old_peer]);
    assert!(fixture.store.batch_deadlines.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn unconfirmed_batch_preserves_only_the_original_live_grants_without_replaying() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    let due = Instant::now() + Duration::from_millis(1500);
    fixture.owners[0].renew_until(due).unwrap();
    let peer_deadline = fixture.owners[1].established_deadline();
    *fixture.store.batch_reply.lock().unwrap() =
        BatchReply::Failure(OwnershipError::Unavailable("uncertain commit".into()));
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.manager.is_ready());
    assert_eq!(fixture.owners[0].established_deadline(), Some(due));
    assert_eq!(fixture.owners[1].established_deadline(), peer_deadline);
    assert_eq!(*fixture.store.batch_deadlines.lock().unwrap(), [due]);
    assert!(matches!(
        fixture.store.batch_events.lock().unwrap().as_slice(),
        [RenewalEvent::Heartbeat, RenewalEvent::Batch(ids), RenewalEvent::Observe(read)]
            if ids.len() == 2 && ids == read
    ));
}

#[tokio::test(start_paused = true)]
async fn lost_batch_reply_never_replays_or_publishes_a_new_deadline() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    let due = Instant::now() + Duration::from_secs(4);
    for owner in &fixture.owners {
        owner.renew_until(due).unwrap();
    }
    tokio::time::advance(Duration::from_millis(250)).await;
    *fixture.store.batch_reply.lock().unwrap() = BatchReply::LostReply;
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture
        .owners
        .iter()
        .all(|o| o.established_deadline() == Some(due)));
    assert!(matches!(
        fixture.store.batch_events.lock().unwrap().as_slice(),
        [RenewalEvent::Heartbeat, RenewalEvent::Batch(ids), RenewalEvent::Observe(read)]
            if ids == read && ids.len() == 2
    ));
    tokio::time::sleep_until(due).await;
    assert!(fixture.owners.iter().all(|o| !o.is_current()));
}

#[tokio::test(start_paused = true)]
async fn ambiguous_batch_cancels_only_the_replaced_epoch() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    let replaced = &fixture.owners[0].token;
    let due = Instant::now() + Duration::from_secs(4);
    fixture.owners[1].renew_until(due).unwrap();
    fixture.store.release(replaced).await.unwrap();
    let successor = fixture
        .store
        .acquire(&replaced.agent_id, &replaced.instance_id)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(successor.token.epoch, replaced.epoch);
    *fixture.store.batch_reply.lock().unwrap() =
        BatchReply::Failure(OwnershipError::Unavailable("uncertain reply".into()));
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.owners[0].receiver_cancelled());
    assert_eq!(fixture.owners[1].established_deadline(), Some(due));
    assert_eq!(fixture.store.batch_deadlines.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn uncertain_batch_readback_cannot_cross_the_deadline_or_drain() {
    for drain in [false, true] {
        let fixture =
            Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
        let due = Instant::now() + Duration::from_secs(5);
        for owner in &fixture.owners {
            owner.renew_until(due).unwrap();
        }
        *fixture.store.batch_reply.lock().unwrap() = BatchReply::LostReply;
        fixture.store.gate.store(true, Ordering::SeqCst);
        let manager = fixture.manager.clone();
        let task = tokio::spawn(async move { manager.maintain_step().await });
        fixture.store.entered.notified().await;
        fixture.store.resume.notify_one();
        fixture.store.entered.notified().await;
        if drain {
            fixture.manager.stop_admission();
            fixture.store.resume.notify_one();
        }
        let _ = task.await.unwrap();
        if drain {
            assert!(!fixture.manager.is_ready());
        } else {
            assert!(fixture.owners.iter().all(|o| o.receiver_cancelled()));
        }
        assert!(fixture
            .owners
            .iter()
            .all(|o| o.established_deadline() <= Some(due)));
        assert_eq!(fixture.store.batch_deadlines.lock().unwrap().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn a_timed_out_observation_cannot_replay_or_extend_any_owner() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    let leases = fixture.leases().await;
    fixture.store.gate.store(true, Ordering::SeqCst);
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.manager.is_ready());
    assert!(fixture
        .owners
        .iter()
        .all(|owner| owner.receiver_cancelled()));
    assert_eq!(fixture.leases().await, leases);
    assert!(matches!(
        fixture.store.batch_events.lock().unwrap().as_slice(),
        [RenewalEvent::Heartbeat, RenewalEvent::Observe(ids)] if ids.len() == 2
    ));
}

#[tokio::test(start_paused = true)]
async fn a_recovered_heartbeat_renews_even_a_fresh_batch() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    fixture.store.heartbeat_mode.store(7, Ordering::SeqCst);
    let crate::agent_ownership::coordination::MaintenanceStep::RetryAt(next) =
        fixture.manager.maintain_step().await.unwrap()
    else {
        panic!("expected a transient heartbeat failure");
    };
    tokio::time::sleep_until(next).await;
    fixture.store.heartbeat_mode.store(0, Ordering::SeqCst);
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.owners.iter().all(|owner| owner.is_current()));
    assert!(matches!(
        fixture.store.batch_events.lock().unwrap().as_slice(),
        [RenewalEvent::Heartbeat, RenewalEvent::Heartbeat, RenewalEvent::Batch(ids)] if ids.len() == 2
    ));
}

#[tokio::test(start_paused = true)]
async fn blocked_batch_preserves_a_second_heartbeat_after_a_transient_refusal() {
    use crate::agent_ownership::coordination::MaintenanceStep;
    let fixture =
        Fixture::with_batch_policy(3, true, true, MaintenancePolicy::ContainFailures).await;
    fixture.store.heartbeat_mode.store(17, Ordering::SeqCst);
    *fixture.store.batch_delay.lock().unwrap() = Duration::from_secs(3);
    let manager = &fixture.manager;
    manager.maintain_step().await.unwrap();
    let expires = *manager.member_deadline.lock().unwrap();
    assert!(fixture.owners.iter().all(|owner| !owner.is_current()));
    fixture.store.heartbeat_mode.store(11, Ordering::SeqCst);
    let call = manager.maintain_step();
    tokio::pin!(call);
    assert!(futures_util::poll!(&mut call).is_pending());
    tokio::time::advance(Duration::from_millis(364)).await;
    fixture.store.resume.notify_one();
    let MaintenanceStep::RetryAt(next) = call.await.unwrap() else {
        panic!("expected a retry after a transient heartbeat error");
    };
    assert!(next < expires, "the slow batch left no heartbeat retry");
    fixture.store.heartbeat_mode.store(0, Ordering::SeqCst);
    tokio::time::sleep_until(next).await;
    assert!(matches!(
        manager.maintain_step().await.unwrap(),
        MaintenanceStep::Confirmed { .. }
    ));
    assert!(manager.is_ready());
    assert!(fixture.owners.iter().all(|owner| !owner.is_current()));
}

#[tokio::test(start_paused = true)]
async fn slow_heartbeat_and_partial_retry_share_one_admission_deadline() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    fixture.store.heartbeat_mode.store(17, Ordering::SeqCst);
    *fixture.store.batch_reply.lock().unwrap() = BatchReply::PartialOnce;
    *fixture.store.batch_delay.lock().unwrap() = Duration::from_millis(200);
    let started = Instant::now();
    fixture.manager.maintain_step().await.unwrap();
    let cutoff = started + Duration::from_millis(SHORT_MEMBER_LEASE_MS)
        - crate::agent_ownership::coordination::heartbeat_retry::HEARTBEAT_RETRY_BUDGET;
    assert_eq!(
        *fixture.store.batch_deadlines.lock().unwrap(),
        [cutoff, cutoff]
    );
    assert!(fixture.owners.iter().all(|owner| owner.is_current()));
}

#[tokio::test(start_paused = true)]
async fn a_slow_batch_leaves_time_to_confirm_the_next_member_heartbeat() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    fixture.store.heartbeat_mode.store(17, Ordering::SeqCst);
    *fixture.store.batch_delay.lock().unwrap() = Duration::from_secs(3);
    fixture
        .manager
        .maintain_step()
        .await
        .expect("a slow owner batch must not expire the member");
    fixture.store.heartbeat_mode.store(0, Ordering::SeqCst);
    assert!(fixture.manager.is_ready());
    assert!(fixture.owners.iter().all(|owner| !owner.is_current()));
    fixture.manager.maintain_step().await.unwrap();
    assert_eq!(fixture.store.heartbeat_starts.lock().unwrap().len(), 2);
    assert!(fixture.manager.is_ready());
    assert!(fixture.owners.iter().all(|owner| !owner.is_current()));
}

#[tokio::test(start_paused = true)]
async fn a_confirmed_batch_before_the_heartbeat_window_keeps_its_owners() {
    let fixture =
        Fixture::with_batch_policy(2, true, true, MaintenancePolicy::ContainFailures).await;
    fixture.store.heartbeat_mode.store(17, Ordering::SeqCst);
    *fixture.store.batch_delay.lock().unwrap() = Duration::from_millis(500);
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.manager.is_ready());
    assert!(fixture.owners.iter().all(|owner| owner.is_current()));
}

#[tokio::test(start_paused = true)]
async fn legacy_batches_do_not_reserve_an_unused_retry_window() {
    let fixture = Fixture::with_batch(2, true, true).await;
    fixture.store.heartbeat_mode.store(17, Ordering::SeqCst);
    *fixture.store.batch_delay.lock().unwrap() = Duration::from_millis(1200);
    fixture.manager.maintain_step().await.unwrap();
    assert!(fixture.manager.is_ready());
    assert!(fixture.owners.iter().all(|owner| owner.is_current()));
}

#[tokio::test(start_paused = true)]
async fn batch_renewal_submits_every_exact_token_once() {
    let fixture = Fixture::with_batch(17, true, true).await;
    let now = Instant::now();
    for (index, owner) in fixture.owners.iter().enumerate() {
        owner
            .renew_until(now + Duration::from_millis(14_000 - index as u64))
            .unwrap();
    }
    fixture.manager.maintain().await.unwrap();
    let expected: Vec<_> = fixture
        .owners
        .iter()
        .map(|owner| owner.token.agent_id.clone())
        .collect();
    assert_eq!(
        *fixture.store.batch_events.lock().unwrap(),
        [RenewalEvent::Heartbeat, RenewalEvent::Batch(expected)]
    );
    assert!(fixture
        .owners
        .iter()
        .all(|owner| owner.established_deadline() > Some(now + Duration::from_secs(14))));
}

#[tokio::test(start_paused = true)]
async fn batch_renewal_preserves_the_disabled_and_unsupported_paths() {
    for (supported, enabled) in [(true, false), (false, true)] {
        let fixture = Fixture::with_batch(1, supported, enabled).await;
        *fixture.store.reply.lock().unwrap() = Reply::Renew;
        fixture.manager.maintain().await.unwrap();
        assert_eq!(fixture.store.calls.load(Ordering::SeqCst), 1);
        assert!(fixture
            .store
            .batch_events
            .lock()
            .unwrap()
            .iter()
            .all(|event| !matches!(event, RenewalEvent::Batch(_))));
    }
    let empty = Fixture::with_batch(0, true, true).await;
    empty.manager.maintain().await.unwrap();
    assert_eq!(
        *empty.store.batch_events.lock().unwrap(),
        [RenewalEvent::Heartbeat]
    );
}

#[tokio::test(start_paused = true)]
async fn slow_full_set_renewal_stays_in_the_same_heartbeat() {
    let fixture = Fixture::with_batch(17, true, true).await;
    *fixture.store.batch_delay.lock().unwrap() = Duration::from_millis(1600);
    fixture.manager.maintain().await.unwrap();
    let events = fixture.store.batch_events.lock().unwrap();
    assert!(
        matches!(events.as_slice(), [RenewalEvent::Heartbeat, RenewalEvent::Batch(ids)] if ids.len() == 17)
    );
    assert!(fixture.owners.iter().all(|owner| owner.is_current()));
}

#[tokio::test(start_paused = true)]
async fn partial_match_reads_the_set_once_and_retries_in_bulk() {
    for repeat_partial in [false, true] {
        let fixture = Fixture::with_batch(3, true, true).await;
        *fixture.store.batch_reply.lock().unwrap() = if repeat_partial {
            BatchReply::Partial
        } else {
            BatchReply::PartialOnce
        };
        fixture.manager.maintain().await.unwrap();
        let events = fixture.store.batch_events.lock().unwrap();
        assert!(matches!(
            events.as_slice(),
            [
                RenewalEvent::Heartbeat,
                RenewalEvent::Batch(original),
                RenewalEvent::Observe(observed),
                RenewalEvent::Batch(retry),
            ] if original.len() == 3 && original == observed && original == retry
        ));
        assert!(fixture.manager.is_ready());
        assert!(fixture
            .owners
            .iter()
            .all(|owner| owner.is_current() != repeat_partial));
    }
}

#[tokio::test(start_paused = true)]
async fn batch_renewal_rejects_wrong_receipts_and_never_falls_back_on_uncertainty() {
    let wrong = Fixture::with_batch(2, true, true).await;
    *wrong.store.batch_reply.lock().unwrap() = BatchReply::DifferentToken;
    assert!(matches!(
        wrong.manager.maintain().await,
        Err(OwnershipError::Invalid(_))
    ));
    wrong.assert_failed();
    assert_eq!(wrong.store.batch_events.lock().unwrap().len(), 2);

    let uncertain = Fixture::with_batch(2, true, true).await;
    *uncertain.store.batch_reply.lock().unwrap() =
        BatchReply::Failure(OwnershipError::Unavailable("uncertain commit".into()));
    uncertain.manager.maintain().await.unwrap();
    assert!(uncertain
        .owners
        .iter()
        .all(|owner| owner.receiver_cancelled()));
    assert!(uncertain.manager.is_ready());
    assert_eq!(uncertain.store.batch_events.lock().unwrap().len(), 2);

    let stale = Fixture::with_batch(1, true, true).await;
    *stale.store.batch_reply.lock().unwrap() = BatchReply::Failure(OwnershipError::Stale);
    assert!(matches!(
        stale.manager.maintain().await,
        Err(OwnershipError::Stale)
    ));
    stale.assert_failed();
    assert_eq!(stale.store.batch_events.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn cancellation_during_a_renewal_deadline_check_keeps_the_peer_serving() {
    for (stage, dispatches, partial) in [
        ("owner_dispatch_deadline", 1, false),
        ("owner_dispatch_deadline", 2, true),
        ("owner_result_deadline", 1, false),
    ] {
        for retire in [false, true] {
            let fixture = Fixture::with_batch(2, true, true).await;
            if partial {
                *fixture.store.batch_reply.lock().unwrap() = BatchReply::PartialOnce;
            }
            let [target, peer] = fixture.owners.as_slice() else {
                panic!("expected two authorities");
            };
            let original = peer.established_deadline();
            let target_id = target.token.agent_id.clone();
            let checks = Cell::new(0);
            BEFORE_RENEWAL_DEADLINE
                .scope(
                    Box::new(move |owner, current_stage| {
                        if owner.token.agent_id == target_id && current_stage == stage {
                            checks.set(checks.get() + 1);
                            if checks.get() == dispatches {
                                if retire {
                                    owner.retiring.store(true, Ordering::Release);
                                    owner.revoke();
                                } else {
                                    assert_eq!(
                                        owner.cancel_receiver(),
                                        ReceiverCancellation::CancelledWhileLive
                                    );
                                }
                            }
                        }
                    }),
                    async {
                        tokio::time::advance(Duration::from_millis(100)).await;
                        fixture.manager.maintain().await.unwrap();
                    },
                )
                .await;

            assert!(target.established_deadline().is_none(), "{stage}");
            assert!(peer.established_deadline() > original, "{stage}");
            assert!(fixture.manager.is_ready(), "{stage}");
            assert!(!*fixture.manager.failure_signal().borrow(), "{stage}");
        }
    }
}

#[tokio::test(start_paused = true)]
async fn planned_stop_fences_successful_owner_replies() {
    for batch in [false, true] {
        let fixture = Fixture::with_batch(1, true, batch).await;
        let established = fixture.owners[0].established_deadline().unwrap();
        tokio::time::advance(Duration::from_millis(100)).await;
        *fixture.store.reply.lock().unwrap() = Reply::Renew;
        fixture.store.gate.store(true, Ordering::SeqCst);
        let manager = fixture.manager.clone();
        let tick = tokio::spawn(async move { manager.maintain_legacy_confirmed().await });
        fixture.store.entered.notified().await;
        fixture.manager.stop_admission();
        fixture.store.resume.notify_one();
        assert!(tick.await.unwrap().unwrap().is_none());
        assert_eq!(fixture.owners[0].established_deadline(), Some(established));
        assert!(!*fixture.manager.failure_signal().borrow());
    }
}

#[tokio::test(start_paused = true)]
async fn planned_stop_rejects_a_held_batch_with_a_different_token() {
    let fixture = Fixture::with_batch(2, true, true).await;
    *fixture.store.batch_reply.lock().unwrap() = BatchReply::DifferentToken;
    fixture.store.gate.store(true, Ordering::SeqCst);
    let mut tick = Box::pin(fixture.manager.maintain_legacy_confirmed());
    assert!(futures_util::poll!(&mut tick).is_pending());
    fixture.store.entered.notified().await;
    fixture.manager.stop_admission();
    fixture.store.resume.notify_one();
    assert!(matches!(tick.await, Err(OwnershipError::Invalid(_))));
    fixture.assert_failed();
}

#[tokio::test(start_paused = true)]
async fn batch_renewal_keeps_deliberate_retirement_from_reviving() {
    let fixture = Fixture::with_batch(2, true, true).await;
    fixture.store.gate.store(true, Ordering::SeqCst);
    let manager = fixture.manager.clone();
    let task = tokio::spawn(async move { manager.maintain().await });
    fixture.store.entered.notified().await;
    fixture.owners[0].retiring.store(true, Ordering::Release);
    fixture.owners[0].revoke();
    fixture.store.resume.notify_one();
    task.await.unwrap().unwrap();
    assert!(!fixture.owners[0].is_current());
    assert!(fixture.owners[1].is_current());
    assert!(fixture.manager.is_ready());
}

#[tokio::test(start_paused = true)]
async fn batch_renewal_is_fenced_by_the_existing_owner_and_member_deadlines() {
    for member in [true, false] {
        let fixture = Fixture::with_batch(1, true, true).await;
        if member {
            fixture.store.heartbeat_mode.store(5, Ordering::SeqCst);
        } else {
            fixture.owners[0]
                .renew_until(Instant::now() + Duration::from_millis(500))
                .unwrap();
        }
        fixture.store.gate.store(true, Ordering::SeqCst);
        assert!(matches!(
            fixture.manager.maintain().await,
            Err(OwnershipError::Stale)
        ));
        fixture.assert_failed();
    }
}

#[tokio::test(start_paused = true)]
async fn cancelling_batch_maintenance_drops_the_call_and_releases_the_lane() {
    let fixture = Fixture::with_batch(1, true, true).await;
    fixture.store.gate.store(true, Ordering::SeqCst);
    let manager = fixture.manager.clone();
    let task = tokio::spawn(async move { manager.maintain().await });
    fixture.store.entered.notified().await;
    let established = fixture.owners[0].established_deadline();
    task.abort();
    assert!(matches!(task.await, Err(error) if error.is_cancelled()));
    assert_eq!(fixture.owners[0].established_deadline(), established);
    fixture.store.gate.store(false, Ordering::SeqCst);
    tokio::time::advance(Duration::from_millis(300)).await;
    fixture.manager.maintain().await.unwrap();
    assert!(fixture.owners[0].established_deadline() > established);
}

#[tokio::test(start_paused = true)]
async fn fresh_challenge_renews_after_an_unjoined_success_and_live_batches() {
    use cma_sandbox_adapter::owner_protocol::TransportAuthority;

    let fixture =
        Fixture::with_batch_policy(1, true, true, MaintenancePolicy::ContainFailures).await;
    let owner = &fixture.owners[0];
    let store = &fixture.store;
    *store.reply.lock().unwrap() = Reply::Renew;
    let acquired = fixture.leases().await.remove(0);
    tokio::time::advance(Duration::from_millis(100)).await;
    store.gate.store(true, Ordering::SeqCst);
    tokio::select! {
        result = owner.renew_for_challenge() => panic!("gated renewal returned {result:?}"),
        () = store.entered.notified() => (),
    }
    // Dropping the challenge leaves its admitted store write in custody.
    store.gate.store(false, Ordering::SeqCst);
    store.resume.notify_one();
    let first = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let lease = fixture.leases().await.remove(0);
            if lease.expires_at_ms > acquired.expires_at_ms {
                break lease;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .unwrap();

    for _ in 0..5 {
        tokio::time::advance(Duration::from_secs(3)).await;
        fixture.manager.maintain_step().await.unwrap();
    }
    let batch = fixture.leases().await.remove(0);
    let now_ms = store.membership().await.unwrap().now_ms;
    assert!(first.expires_at_ms <= now_ms && now_ms < batch.expires_at_ms);
    assert_eq!(batch.token, first.token);
    assert!(owner.is_current());
    assert_eq!(store.calls.load(Ordering::SeqCst), 1);

    tokio::time::advance(Duration::from_millis(1)).await;
    owner
        .renew_for_challenge()
        .await
        .expect("fresh challenge must renew the live owner");
    assert_eq!(store.calls.load(Ordering::SeqCst), 2);
    let renewed = fixture.leases().await.remove(0);
    assert_eq!(renewed.token, first.token);
    assert!(renewed.expires_at_ms > batch.expires_at_ms);
}

#[tokio::test(start_paused = true)]
async fn overlapping_challenges_share_the_unfinished_renewal() {
    use cma_sandbox_adapter::owner_protocol::TransportAuthority;

    let fixture = Fixture::with_policy(1, MaintenancePolicy::ContainFailures).await;
    let owner = &fixture.owners[0];
    let store = &fixture.store;
    *store.reply.lock().unwrap() = Reply::Renew;
    store.gate.store(true, Ordering::SeqCst);
    let first = owner.renew_for_challenge();
    tokio::pin!(first);
    tokio::select! {
        result = &mut first => panic!("gated renewal returned {result:?}"),
        () = store.entered.notified() => (),
    }
    let second = owner.renew_for_challenge();
    tokio::pin!(second);
    assert!(futures_util::poll!(&mut second).is_pending());
    store.gate.store(false, Ordering::SeqCst);
    store.resume.notify_one();
    tokio::try_join!(first, second).unwrap();
    assert_eq!(store.calls.load(Ordering::SeqCst), 1);
    assert!(owner.is_current());
}

#[tokio::test(start_paused = true)]
async fn dropping_a_challenge_preserves_the_ordinary_stores_admitted_write() {
    use cma_sandbox_adapter::owner_protocol::TransportAuthority;

    let fixture = Fixture::with_policy(1, MaintenancePolicy::ContainFailures).await;
    let owner = &fixture.owners[0];
    let store = &fixture.store;
    *store.reply.lock().unwrap() = Reply::Renew;
    let prior = fixture.leases().await.remove(0);
    store.gate.store(true, Ordering::SeqCst);
    tokio::select! {
        result = owner.renew_for_challenge() => panic!("unexpected renewal {result:?}"),
        () = store.entered.notified() => (),
    }
    tokio::time::advance(Duration::from_millis(STORE_DEADLINE_MS + 100)).await;
    tokio::task::yield_now().await;
    store.gate.store(false, Ordering::SeqCst);
    store.resume.notify_one();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let current = fixture.leases().await.remove(0);
            assert_eq!(current.token, prior.token);
            if current.expires_at_ms > prior.expires_at_ms {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await
    .expect("admitted renewal must outlive the caller's wait");
    assert_eq!(store.calls.load(Ordering::SeqCst), 1);
}
