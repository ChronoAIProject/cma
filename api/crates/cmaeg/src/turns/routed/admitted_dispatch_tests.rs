use super::*;
use crate::turns::routed::test_support::{supported, Setup};

#[tokio::test]
async fn admitted_wakeup_uses_the_confirmed_plan_but_direct_dispatch_reads_storage() {
    for local in [false, true] {
        let setup = Setup::new(supported()).await;
        setup
            .server
            .memory
            .interaction_reads
            .lock()
            .unwrap()
            .clear();
        let admitted = Arc::new(setup.plan.clone());
        let result = setup
            .dispatcher
            .dispatch_with_recovery(
                &setup.plan.identity,
                &setup.target().id,
                "worker",
                None,
                local.then_some(&admitted),
            )
            .await
            .unwrap();
        assert!(matches!(result, DispatchOutcome::Replay { .. }));
        let reads = setup.server.memory.interaction_reads.lock().unwrap();
        assert_eq!(
            reads.get(&setup.plan.admission_id).copied().unwrap_or(0),
            usize::from(!local)
        );
        assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    }
}

struct ExpireAtDispatch(Arc<std::sync::atomic::AtomicI64>);
impl crate::turns::observer::ActivityObserver for ExpireAtDispatch {
    fn checkpoint<'a>(
        &'a self,
        _: &'a cmaeg_core::ids::RecordId,
        _: &'a cmaeg_core::ids::EventId,
        change: crate::activity::Change,
    ) -> futures_util::future::BoxFuture<'a, ()> {
        Box::pin(async move {
            if change.state == Some(crate::activity::ConsumerState::Dispatching) {
                tokio::task::yield_now().await;
                self.0.fetch_add(31, std::sync::atomic::Ordering::SeqCst);
            }
        })
    }
}

#[tokio::test]
async fn lease_loss_during_dispatch_observation_prevents_the_provider_post() {
    let setup = Setup::new(supported()).await;
    let journal = setup
        .journal()
        .clone()
        .with_observer(Arc::new(ExpireAtDispatch(
            setup.server.memory.clock.clone(),
        )));
    let dispatcher = Dispatcher::new(
        setup.server.store(),
        journal,
        setup.current.clone(),
        setup.port.clone(),
    );
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, &setup.target().id, "worker")
            .await,
        Err(ExecutionError::LostLease)
    ));
    assert!(setup.port.starts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn recovery_rejects_corruption_and_local_wakeup_cannot_change_identity_or_authority() {
    let setup = Setup::new(supported()).await;
    setup
        .server
        .memory
        .rows
        .lock()
        .unwrap()
        .get_mut(&setup.plan.admission_id)
        .unwrap()
        .blob[0] ^= 1;
    assert!(matches!(
        setup.dispatch().await,
        Err(ExecutionError::Corrupt)
    ));
    let admitted = Arc::new(setup.plan.clone());
    let mut unrelated = setup.plan.identity.clone();
    unrelated.event_id = cmaeg_core::ids::EventId::new("unrelated").unwrap();
    assert!(matches!(
        setup
            .dispatcher
            .dispatch_with_recovery(
                &unrelated,
                &setup.target().id,
                "worker",
                None,
                Some(&admitted),
            )
            .await,
        Err(ExecutionError::Invalid)
    ));
    setup
        .current
        .revoke_at
        .store(1, std::sync::atomic::Ordering::SeqCst);
    assert!(matches!(
        setup
            .dispatcher
            .dispatch_with_recovery(
                &setup.plan.identity,
                &setup.target().id,
                "worker",
                None,
                Some(&admitted),
            )
            .await,
        Err(ExecutionError::AuthorityChanged)
    ));
    assert!(setup.port.starts.lock().unwrap().is_empty());
}
