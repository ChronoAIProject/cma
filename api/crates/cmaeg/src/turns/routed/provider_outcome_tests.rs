use super::*;
use crate::{
    channels::resolver::ResolvedChannel,
    ingress::routing_store::{
        test_server::{Fault, Memory},
        AdmittedPlan, StoredTarget,
    },
    telemetry::external_outcome::ATTEMPTS,
};
use cmaeg_core::channel::{ProviderBinding, Secret};
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::sync::{atomic::Ordering, Arc, Mutex};

#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn subscribe(&self) -> tracing::subscriber::DefaultGuard {
        let writer = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .json()
                .with_ansi(false)
                .with_writer(move || writer.clone())
                .finish(),
        )
    }

    fn observations(&self) -> Vec<Value> {
        let bytes = self.0.lock().unwrap();
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .map(|row| row["fields"].clone())
            .filter(|fields| fields["message"] == "Observed external operation outcome")
            .collect()
    }
}

struct ProviderFault {
    port: Arc<Port>,
    memory: Arc<Memory>,
    after_start: Mutex<Option<AfterStart>>,
}

enum AfterStart {
    LoseCommitAck(String),
    ExpireLease,
}

impl ExecutionPort for ProviderFault {
    fn support(&self, binding: &ProviderBinding) -> RecoverySupport {
        self.port.support(binding)
    }

    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        ExecutionPort::prepare(self.port.as_ref(), plan, target, current)
    }

    fn start<'a>(
        &'a self,
        body: &'a FrozenTurn,
        binding: &'a ProviderBinding,
        credential: &'a Secret,
    ) -> BoxFuture<'a, StartResult> {
        Box::pin(async move {
            let result = self.port.start(body, binding, credential).await;
            match self.after_start.lock().unwrap().take() {
                Some(AfterStart::LoseCommitAck(id)) => {
                    *self.memory.fault.lock().unwrap() = Some(Fault {
                        id,
                        store: true,
                        lose_read: true,
                        skip: 0,
                    });
                }
                Some(AfterStart::ExpireLease) => {
                    self.memory.clock.fetch_add(31, Ordering::SeqCst);
                }
                None => {}
            }
            result
        })
    }
}

fn observe(setup: &Setup, port: Arc<dyn ExecutionPort>) -> Dispatcher {
    let mut journal = setup.journal().clone();
    journal.external_outcomes = Some(Default::default());
    Dispatcher::new(setup.server.store(), journal, setup.current.clone(), port)
}

fn assert_attempt(metrics: &str, result: &str) {
    let samples: Vec<_> = metrics
        .lines()
        .filter(|line| line.starts_with(ATTEMPTS))
        .collect();
    assert_eq!(samples.len(), 1, "{metrics}");
    let sample = samples[0];
    assert!(
        sample.contains("stage=\"provider_start\"")
            && sample.contains("action=\"retry_original_request\"")
            && sample.contains(&format!("result=\"{result}\""))
            && sample.ends_with(" 1"),
        "{sample}"
    );
}

#[tokio::test]
async fn committed_acceptance_with_lost_ack_is_observed_on_replay() {
    let captured = Captured::default();
    let _trace = captured.subscribe();
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let setup = Setup::new(supported()).await;
    let target = setup.target().id.clone();
    let port = Arc::new(ProviderFault {
        port: setup.port.clone(),
        memory: setup.server.memory.clone(),
        after_start: Mutex::new(Some(AfterStart::LoseCommitAck(target.clone()))),
    });
    let first = observe(&setup, port.clone())
        .dispatch(&setup.plan.identity, &target, "first")
        .await;
    assert_eq!(first.err(), Some(ExecutionError::Uncertain));
    assert!(matches!(
        super::super::delivery_tests::stored(&setup).await.phase,
        Phase::Accepted { .. }
    ));
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);

    let DispatchOutcome::Replay {
        body,
        response_id,
        durable_cursor,
        ..
    } = observe(&setup, port)
        .dispatch(&setup.plan.identity, &target, "restart")
        .await
        .unwrap()
    else {
        panic!("expected replay of the retained acceptance");
    };
    assert_eq!(response_id, "resp_1");
    assert_eq!(durable_cursor, None);
    let starts = setup.port.starts.lock().unwrap();
    assert_eq!(starts.len(), 1);
    assert_eq!(storage::bytes(&body).unwrap(), starts[0].0);
    assert!(!recorder.handle().render().contains(ATTEMPTS));

    let observations = captured.observations();
    assert_eq!(observations.len(), 2, "{observations:?}");
    let [waiting, accepted] = observations.as_slice() else {
        unreachable!()
    };
    assert_eq!(waiting["reason"], "receipt_write_unconfirmed");
    assert_eq!(waiting["record_confirmation"], "unconfirmed");
    assert_eq!(accepted["outcome"], "accepted_pending");
    assert_eq!(accepted["record_confirmation"], "confirmed");
    assert_eq!(accepted["action"], "replay_response");
    assert_eq!(waiting["operation_hash"], accepted["operation_hash"]);
}

#[tokio::test]
async fn rejected_reconciliation_is_counted() {
    let captured = Captured::default();
    let _trace = captured.subscribe();
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let setup = Setup::new(supported()).await;
    let dispatcher = observe(&setup, setup.port.clone());
    let target = &setup.target().id;
    *setup.port.next.lock().unwrap() = Some(StartResult::Unknown);
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, target, "first")
            .await
            .unwrap(),
        DispatchOutcome::Retry(delay) if delay == std::time::Duration::from_secs(5)
    ));
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    *setup.port.next.lock().unwrap() = Some(StartResult::Rejected {
        code: "forbidden".into(),
    });
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, target, "second")
            .await
            .unwrap(),
        DispatchOutcome::Terminal(Phase::Refused { .. })
    ));
    let starts = setup.port.starts.lock().unwrap();
    assert_eq!(starts.len(), 2);
    assert_eq!(starts[0].0, starts[1].0);
    assert_attempt(&recorder.handle().render(), "rejected");
    assert_eq!(
        captured.observations().last().unwrap()["outcome"],
        "rejected"
    );
}

#[tokio::test]
async fn provider_non_admission_after_uncertainty_retains_custody_and_retries() {
    for second in [
        StartResult::NotAccepted,
        StartResult::NotAcceptedWithCode {
            retry_after: None,
            code: "verified_sender_context_unavailable".into(),
        },
    ] {
        let captured = Captured::default();
        let _trace = captured.subscribe();
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let setup = Setup::new(supported()).await;
        let dispatcher = observe(&setup, setup.port.clone());
        let target = &setup.target().id;
        *setup.port.next.lock().unwrap() = Some(StartResult::Unknown);
        assert!(matches!(
            dispatcher
                .dispatch(&setup.plan.identity, target, "first")
                .await
                .unwrap(),
            DispatchOutcome::Retry(delay) if delay == std::time::Duration::from_secs(5)
        ));
        setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
        *setup.port.next.lock().unwrap() = Some(second);
        assert!(matches!(
            dispatcher
                .dispatch(&setup.plan.identity, target, "second")
                .await
                .unwrap(),
            DispatchOutcome::Retry(_)
        ));
        assert!(matches!(
            super::super::delivery_tests::stored(&setup).await.phase,
            Phase::Unknown
        ));
        let starts = setup.port.starts.lock().unwrap();
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].0, starts[1].0);
        assert_attempt(&recorder.handle().render(), "retry_required");
        assert_eq!(
            captured.observations().last().unwrap()["outcome"],
            "retry_pending"
        );
    }
}

#[tokio::test]
async fn started_recovery_counts_unconfirmed_writes_and_lost_authority() {
    for (error, sample, reason) in [
        (
            ExecutionError::Uncertain,
            "unavailable",
            "receipt_write_unconfirmed",
        ),
        (
            ExecutionError::LostLease,
            "refused",
            "recovery_authority_lost",
        ),
    ] {
        let captured = Captured::default();
        let _trace = captured.subscribe();
        let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
        let _recorder = metrics::set_default_local_recorder(&recorder);
        let setup = Setup::new(supported()).await;
        let target = &setup.target().id;
        let port = Arc::new(ProviderFault {
            port: setup.port.clone(),
            memory: setup.server.memory.clone(),
            after_start: Mutex::new(None),
        });
        let dispatcher = observe(&setup, port.clone());
        *setup.port.next.lock().unwrap() = Some(StartResult::Unknown);
        assert!(matches!(
            dispatcher
                .dispatch(&setup.plan.identity, target, "first")
                .await
                .unwrap(),
            DispatchOutcome::Retry(delay) if delay == std::time::Duration::from_secs(5)
        ));
        setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
        *port.after_start.lock().unwrap() = Some(if error == ExecutionError::Uncertain {
            AfterStart::LoseCommitAck(target.clone())
        } else {
            AfterStart::ExpireLease
        });

        assert_eq!(
            dispatcher
                .dispatch(&setup.plan.identity, target, "second")
                .await
                .err(),
            Some(error.clone())
        );
        let phase = super::super::delivery_tests::stored(&setup).await.phase;
        if error == ExecutionError::Uncertain {
            assert!(matches!(
                phase,
                Phase::Accepted {
                    durable_cursor: None,
                    ..
                }
            ));
        } else {
            assert_eq!(phase, Phase::Starting);
        }
        let starts = setup.port.starts.lock().unwrap();
        assert_eq!(starts.len(), 2);
        assert_eq!(starts[0].0, starts[1].0);
        assert_attempt(&recorder.handle().render(), sample);
        let observations = captured.observations();
        let last = observations.last().unwrap();
        assert_eq!(last["reason"], reason);
        assert_eq!(last["record_confirmation"], "unconfirmed");
    }
}

#[tokio::test]
async fn authority_refusal_before_start_is_not_a_reconciliation_attempt() {
    let captured = Captured::default();
    let _trace = captured.subscribe();
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let setup = Setup::new(supported()).await;
    let dispatcher = observe(&setup, setup.port.clone());
    let target = &setup.target().id;
    *setup.port.next.lock().unwrap() = Some(StartResult::Unknown);
    assert!(matches!(
        dispatcher
            .dispatch(&setup.plan.identity, target, "first")
            .await
            .unwrap(),
        DispatchOutcome::Retry(delay) if delay == std::time::Duration::from_secs(5)
    ));
    setup.server.memory.clock.fetch_add(5, Ordering::SeqCst);
    setup.current.revoke_at.store(0, Ordering::SeqCst);
    assert_eq!(
        dispatcher
            .dispatch(&setup.plan.identity, target, "second")
            .await
            .err(),
        Some(ExecutionError::AuthorityChanged)
    );
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    assert!(!recorder.handle().render().contains(ATTEMPTS));
    assert_eq!(captured.observations().len(), 1);
}

struct InFlightProvider {
    port: Port,
    started: tokio::sync::Notify,
}

impl ExecutionPort for InFlightProvider {
    fn support(&self, binding: &ProviderBinding) -> RecoverySupport {
        self.port.support(binding)
    }

    fn prepare<'a>(
        &'a self,
        plan: &'a AdmittedPlan,
        target: &'a StoredTarget,
        current: &'a ResolvedChannel,
    ) -> BoxFuture<'a, Result<FrozenTurn, ExecutionError>> {
        ExecutionPort::prepare(&self.port, plan, target, current)
    }

    fn start<'a>(
        &'a self,
        body: &'a FrozenTurn,
        binding: &'a ProviderBinding,
        credential: &'a Secret,
    ) -> BoxFuture<'a, StartResult> {
        Box::pin(async move {
            self.port.start(body, binding, credential).await;
            self.started.notify_one();
            std::future::pending().await
        })
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn live_scope_loss_after_provider_start_counts_one_refused_attempt() {
    let captured = Captured::default();
    let _trace = captured.subscribe();
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let _recorder = metrics::set_default_local_recorder(&recorder);
    let h = super::super::replica_test_fixture::Harness::new().await;
    let (owner, mut lease) = h.acquire().await;
    let node = &h.nodes[owner];
    let mut journal = node.journal();
    journal.external_outcomes = Some(Default::default());
    let channel = h.current.channel.lock().unwrap().clone();
    let mut body = frozen(&h.plan, h.target(), &channel, 32);
    body.event_context.event_ref =
        FrozenTurn::event_ref(&h.plan, h.target(), &h.database.keys()).unwrap();
    journal
        .freeze(&mut lease, &h.plan, h.target(), &body)
        .await
        .unwrap();
    journal
        .transition(&mut lease, Phase::Starting)
        .await
        .unwrap();
    journal
        .transition(&mut lease, Phase::Unknown)
        .await
        .unwrap();
    journal.release(&mut lease).await.unwrap();

    let port = Arc::new(InFlightProvider {
        port: Port {
            starts: Mutex::default(),
            prepares: Default::default(),
            support: supported(),
            next: Mutex::default(),
            input_size: 32,
        },
        started: tokio::sync::Notify::new(),
    });
    let dispatcher = Dispatcher::new(node.plans(), journal, h.current.clone(), port.clone());
    let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        tokio::join!(
            dispatcher.dispatch(&h.plan.identity, &h.target().id, "recover"),
            async {
                port.started.notified().await;
                node.lose_work(&h.target().id).await.unwrap();
            }
        )
    })
    .await
    .unwrap();
    assert_eq!(result.err(), Some(ExecutionError::LostLease));
    {
        let starts = port.port.starts.lock().unwrap();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].0, storage::bytes(&body).unwrap());
    }
    assert_attempt(&recorder.handle().render(), "refused");
    let observations = captured.observations();
    let last = observations.last().unwrap();
    assert_eq!(last["reason"], "recovery_authority_lost");
    assert_eq!(last["record_confirmation"], "unconfirmed");
    h.cleanup().await;
}
