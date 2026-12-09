use super::*;
use crate::turns::routed::{delivery_tests::stored, test_support::*};
use cmaeg_core::channel::{ProviderBinding, Secret};
use futures_util::future::BoxFuture;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[tokio::test]
async fn fresh_text_commits_start_and_exact_frozen_binding_together() {
    for attributed in [false, true] {
        let request = fixture::request(
            |value| {
                if attributed {
                    value["routing"]["default_targets"] = serde_json::json!([fixture::NYX]);
                } else {
                    fixture::targets(value);
                }
            },
            fixture::message("plain input"),
        );
        let setup = Setup::with_request(supported(), request).await;
        let journal = setup.journal().clone().with_execution_verifiers(Arc::new(
            crate::turns::execution_receipt::ExecutionVerifiers::configured(attributed),
        ));
        let dispatcher = Dispatcher::new(
            setup.server.store(),
            journal.clone(),
            setup.current.clone(),
            setup.port.clone(),
        );
        let DispatchOutcome::Replay { lease, body, .. } = dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "worker")
            .await
            .unwrap()
        else {
            panic!("accepted");
        };
        assert_eq!(lease.state.version, 3, "claim, frozen start, accepted");
        let encoded = crate::turns::routed::storage::bytes(&body).unwrap();
        assert_eq!(
            crate::turns::routed::storage::bytes(&journal.body(&lease).await.unwrap()).unwrap(),
            encoded
        );
        assert_eq!(setup.port.starts.lock().unwrap()[0].0, encoded);
        assert_eq!(body.execution_binding.is_some(), attributed);
        if let Some(binding) = &body.execution_binding {
            assert!(
                binding
                    == &crate::turns::execution_receipt::ExecutionCommandBinding::for_target(
                        &setup.plan,
                        setup.target()
                    )
            );
        }
    }
}

#[tokio::test]
async fn direct_start_busy_refusal_retries_the_same_frozen_body_and_key() {
    let setup = Setup::new(supported()).await;
    *setup.port.next.lock().unwrap() = Some(StartResult::NotAcceptedWithCode {
        code: "conversation_not_ready".into(),
        retry_after: Some(Duration::from_secs(30)),
    });
    assert!(
        matches!(setup.dispatch().await.unwrap(), DispatchOutcome::Retry(delay) if delay == Duration::from_secs(30))
    );
    let refused = stored(&setup).await;
    assert_eq!(refused.phase, Phase::Prepared);
    setup.server.memory.clock.fetch_add(30, Ordering::SeqCst);
    let DispatchOutcome::Replay { lease, body, .. } = setup.dispatch().await.unwrap() else {
        panic!("retry accepted");
    };
    assert!(lease.state.body == refused.body);
    assert_eq!(body.idempotency_key, setup.target().launch.idempotency_key);
    let starts = setup.port.starts.lock().unwrap();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[0].0, starts[1].0);
    assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn combined_start_requires_confirmation_and_retains_unstarted_body_on_failure() {
    for (committed, lost_read) in [(true, false), (true, true), (false, false)] {
        let setup = Setup::new(supported()).await;
        setup
            .server
            .fault_after(setup.target().id.clone(), committed, lost_read, 1);
        let result = setup.dispatch().await;
        let saved = stored(&setup).await;
        assert!(saved.body.is_some());
        match (committed, lost_read) {
            (true, false) => {
                assert!(matches!(result, Ok(DispatchOutcome::Replay { .. })));
                assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
            }
            (true, true) => {
                assert!(matches!(result, Err(ExecutionError::Uncertain)));
                assert_eq!(saved.phase, Phase::Starting);
                assert!(setup.port.starts.lock().unwrap().is_empty());
            }
            (false, false) => {
                assert!(matches!(result, Err(ExecutionError::LostLease)));
                assert_eq!(saved.phase, Phase::Prepared);
                assert!(setup.port.starts.lock().unwrap().is_empty());
                assert!(matches!(
                    setup.dispatch().await.unwrap(),
                    DispatchOutcome::Replay { .. }
                ));
                assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
            }
            _ => unreachable!(),
        }
    }
}

struct WorkPort {
    inner: Arc<Port>,
    journal: Journal,
    fail: AtomicBool,
    gate: Option<Arc<tokio::sync::Semaphore>>,
    entered: Arc<tokio::sync::Notify>,
}
impl ExecutionPort for WorkPort {
    fn support(&self, binding: &ProviderBinding) -> RecoverySupport {
        self.inner.support(binding)
    }
    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        self.inner.prepare(plan, target, current)
    }
    fn start<'a>(
        &'a self,
        body: &'a FrozenTurn,
        binding: &'a ProviderBinding,
        credential: &'a Secret,
    ) -> BoxFuture<'a, StartResult> {
        self.inner.start(body, binding, credential)
    }
    fn prepare_continuations<'a>(
        &'a self,
        _plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        body: &'a FrozenTurn,
    ) -> ContinuationPreparation<'a> {
        ContinuationPreparation::Work(Box::pin(async move {
            let (state, _) = self.journal.read::<TargetState>(&target.id).await?.unwrap();
            assert_eq!(
                state.phase,
                Phase::Prepared,
                "work cannot run before frozen publication"
            );
            assert_eq!(
                crate::turns::routed::storage::bytes(&self.journal.retained_body(&state).await?)
                    .unwrap(),
                crate::turns::routed::storage::bytes(body).unwrap()
            );
            self.entered.notify_one();
            if let Some(gate) = &self.gate {
                gate.acquire().await.unwrap().forget();
            }
            if self.fail.swap(false, Ordering::SeqCst) {
                Err(ExecutionError::Busy)
            } else {
                Ok(())
            }
        }))
    }
}

#[tokio::test]
async fn continuation_wait_and_failure_keep_prepared_custody_before_any_start() {
    for waiting in [false, true] {
        let setup = Setup::new(supported()).await;
        let port = Arc::new(WorkPort {
            inner: setup.port.clone(),
            journal: setup.journal().clone(),
            fail: AtomicBool::new(!waiting),
            gate: waiting.then(|| Arc::new(tokio::sync::Semaphore::new(0))),
            entered: Arc::default(),
        });
        let dispatcher = Dispatcher::new(
            setup.server.store(),
            setup.journal().clone(),
            setup.current.clone(),
            port.clone(),
        );
        if waiting {
            let (result, ()) = tokio::join!(
                dispatcher.dispatch(&setup.plan.identity, &setup.target().id, "worker"),
                async {
                    port.entered.notified().await;
                    assert_eq!(stored(&setup).await.phase, Phase::Prepared);
                    assert!(setup.port.starts.lock().unwrap().is_empty());
                    port.gate.as_ref().unwrap().add_permits(1);
                }
            );
            assert!(matches!(result.unwrap(), DispatchOutcome::Replay { .. }));
        } else {
            assert!(matches!(
                dispatcher
                    .dispatch(&setup.plan.identity, &setup.target().id, "worker")
                    .await,
                Err(ExecutionError::Busy)
            ));
            let before = stored(&setup).await;
            assert_eq!(before.phase, Phase::Prepared);
            assert!(setup.port.starts.lock().unwrap().is_empty());
            assert!(matches!(
                dispatcher
                    .dispatch(&setup.plan.identity, &setup.target().id, "retry")
                    .await
                    .unwrap(),
                DispatchOutcome::Replay { .. }
            ));
            assert!(stored(&setup).await.body == before.body);
        }
        assert_eq!(setup.port.prepares.load(Ordering::SeqCst), 1);
        assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn staged_body_accepts_same_claim_renewal_but_not_a_successor() {
    for successor in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut lease = setup
            .journal()
            .claim(&setup.plan, setup.target(), "original")
            .await
            .unwrap();
        let body = frozen(
            &setup.plan,
            setup.target(),
            &setup.current.channel.lock().unwrap(),
            64,
        );
        let staged = setup
            .journal()
            .stage_body(&lease, &setup.plan, setup.target(), &body)
            .await
            .unwrap();
        if successor {
            setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
            let mut next = setup
                .journal()
                .claim(&setup.plan, setup.target(), "successor")
                .await
                .unwrap();
            assert_eq!(
                setup.journal().start_staged(&mut lease, &staged).await,
                Err(ExecutionError::LostLease)
            );
            assert_eq!(
                setup.journal().start_staged(&mut next, &staged).await,
                Err(ExecutionError::LostLease)
            );
            let stored = stored(&setup).await;
            assert_eq!(stored.phase, Phase::Pending);
            assert!(stored.body.is_none());
        } else {
            setup.journal().renew(&mut lease).await.unwrap();
            setup
                .journal()
                .start_staged(&mut lease, &staged)
                .await
                .unwrap();
            assert_eq!(lease.state.phase, Phase::Starting);
            assert!(lease.state.body.is_some());
        }
        assert!(setup.port.starts.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn expiry_after_staging_retains_prepared_body_without_a_start_marker() {
    let mut request = fixture::request(fixture::targets, fixture::message("expiring input"));
    fixture::rewrite_ref(&mut request, |event| event.expires_at = fixture::NOW + 5);
    let setup = Setup::with_request(supported(), request).await;
    let mut lease = setup
        .journal()
        .claim(&setup.plan, setup.target(), "worker")
        .await
        .unwrap();
    let body = frozen(
        &setup.plan,
        setup.target(),
        &setup.current.channel.lock().unwrap(),
        64,
    );
    let staged = setup
        .journal()
        .stage_body(&lease, &setup.plan, setup.target(), &body)
        .await
        .unwrap();
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    assert_eq!(
        setup.journal().start_staged(&mut lease, &staged).await,
        Err(ExecutionError::Expired)
    );
    assert_eq!(stored(&setup).await.phase, Phase::Pending);
    setup
        .journal()
        .publish_prepared(&mut lease, &staged)
        .await
        .unwrap();
    assert_eq!(lease.state.phase, Phase::Prepared);
    assert!(lease.state.body.is_some());
    assert!(
        matches!(setup.journal().expire_pending(&mut lease).await.unwrap(), Some(Phase::Refused { code })
        if code == crate::turns::routed::expiry::EXPIRED_BEFORE_START)
    );
    assert!(setup.port.starts.lock().unwrap().is_empty());
}
