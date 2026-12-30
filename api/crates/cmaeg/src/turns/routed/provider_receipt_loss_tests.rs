use super::*;
use crate::{
    channels::resolver::ResolvedChannel,
    ingress::routing_store::{AdmittedPlan, StoredTarget},
};
use cmaeg_core::channel::{ProviderBinding, Secret};
use futures_util::future::BoxFuture;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct ProviderLedger {
    requests: Vec<(String, Vec<u8>)>,
    effects: Vec<String>,
}

struct ReceiptDroppingProvider {
    preparation: Arc<Port>,
    ledger: Mutex<ProviderLedger>,
}

impl ExecutionPort for ReceiptDroppingProvider {
    fn support(&self, binding: &ProviderBinding) -> RecoverySupport {
        self.preparation.support(binding)
    }

    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        ExecutionPort::prepare(self.preparation.as_ref(), plan, target, current)
    }

    fn start<'a>(
        &'a self,
        body: &'a FrozenTurn,
        _: &'a ProviderBinding,
        _: &'a Secret,
    ) -> BoxFuture<'a, StartResult> {
        Box::pin(async move {
            let mut ledger = self.ledger.lock().unwrap();
            let request = (
                body.idempotency_key.as_str().to_owned(),
                storage::bytes(body).unwrap(),
            );
            let first = ledger.requests.is_empty();
            if !self.preparation.support.exact_body_idempotency
                || !ledger.requests.contains(&request)
            {
                ledger.effects.push(request.0.clone());
            }
            ledger.requests.push(request);
            if first {
                StartResult::Unknown
            } else {
                StartResult::Accepted {
                    response_id: "resp_1".into(),
                }
            }
        })
    }
}

#[tokio::test]
async fn receipt_loss_recovers_only_when_the_provider_deduplicates_the_exact_request() {
    for exact_body_idempotency in [false, true] {
        let setup = Setup::new(RecoverySupport {
            exact_body_idempotency,
            response_replay: true,
        })
        .await;
        let provider = Arc::new(ReceiptDroppingProvider {
            preparation: setup.port.clone(),
            ledger: Mutex::default(),
        });
        let mut journal = setup.journal().clone();
        journal.external_outcomes = Some(Default::default());
        let dispatch = |journal: Journal| {
            Dispatcher::new(
                setup.server.store(),
                journal,
                setup.current.clone(),
                provider.clone(),
            )
        };
        let first = dispatch(journal.clone())
            .dispatch(&setup.plan.identity, &setup.target().id, "first")
            .await
            .unwrap();
        if exact_body_idempotency {
            assert!(
                matches!(first, DispatchOutcome::Retry(delay) if delay == std::time::Duration::from_secs(5))
            );
        } else {
            assert!(matches!(first, DispatchOutcome::Unknown));
        }
        assert!(matches!(
            super::super::delivery_tests::stored(&setup).await.phase,
            Phase::Unknown
        ));
        setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
        let result = dispatch(journal)
            .dispatch(&setup.plan.identity, &setup.target().id, "second")
            .await
            .unwrap();
        let ledger = provider.ledger.lock().unwrap();
        assert_eq!(ledger.effects, [ledger.requests[0].0.clone()]);
        if exact_body_idempotency {
            assert!(
                matches!(result, DispatchOutcome::Replay { ref response_id, durable_cursor: None, .. } if response_id == "resp_1")
            );
            assert_eq!(ledger.requests.len(), 2);
            assert_eq!(ledger.requests[0], ledger.requests[1]);
        } else {
            assert!(matches!(result, DispatchOutcome::Unknown));
            assert_eq!(ledger.requests.len(), 1);
        }
    }
}
