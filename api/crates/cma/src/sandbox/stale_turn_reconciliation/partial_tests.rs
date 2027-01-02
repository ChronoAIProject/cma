use std::sync::atomic::{AtomicUsize, Ordering};

use layer2_core::agent_ownership::Authority;
use layer2_core::sandbox::{store::AgentStore, DurableAgentUpdateRecorder};
use layer3_adapter::stale_turn::{StaleTurnEvidence, StaleTurnTarget};
use layer3_adapter::ConversationInputSender;

use super::*;

#[derive(Default)]
struct ProducerWithoutReceipt {
    reads: AtomicUsize,
    stops: AtomicUsize,
}

#[async_trait::async_trait]
impl StaleTurnProducer for ProducerWithoutReceipt {
    async fn observe_stale_turn_seal(
        &self,
        _: &StaleTurnTarget,
        _: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        Err(StaleTurnHold::Unconfirmed)
    }

    async fn request_stale_turn_stop(&self, _: &StaleTurnStopRequest) -> Result<(), StaleTurnHold> {
        self.stops.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

pub(crate) async fn assert_unsealed_probe(
    store: Arc<MongoSandboxStore>,
    manager: Arc<OwnershipCoordinator>,
    owner: &Arc<Authority>,
    candidate: &Candidate,
    now: DateTime,
) {
    let registry = Arc::new(LiveAgentRegistry::default());
    registry.install_ownership(manager.clone());
    let checks = Worker::new(store.clone(), manager, registry.clone(), None).checks;
    let mut reading = candidate.reading();
    let Observation::Quiet {
        target, evidence, ..
    } = checks
        .store
        .observe_for_terminal(candidate, now, &mut reading)
        .await
        .unwrap()
    else {
        panic!("expected a candidate eligible for a receipt read");
    };
    let agent = evidence.snapshot.agent.clone();
    let (_send, receive) = tokio::sync::mpsc::channel(1);
    owner
        .run(async {
            let attachment = registry
                .attach(
                    agent.id.clone(),
                    target.conversation_id.clone(),
                    target.runtime_generation,
                    1,
                    agent.capabilities.clone(),
                    ConversationInputSender::spawn(1, |_| async { Ok(()) }),
                    receive,
                    DurableAgentUpdateRecorder::new(store.clone()),
                )
                .unwrap();
            registry.publish_and_activate(&attachment).unwrap();
        })
        .await
        .unwrap();

    let producer = ProducerWithoutReceipt::default();
    let result = checks
        .try_terminal(candidate, now, target, evidence, &mut reading, |_| {
            Some(&producer)
        })
        .await;
    if candidate.interrupt.is_some() {
        assert_eq!(result, Err("producer_stop_pending"));
        assert_eq!(producer.stops.load(Ordering::Relaxed), 1);
    } else {
        assert_eq!(result, Err("output_uncommitted"));
        assert_eq!(producer.stops.load(Ordering::Relaxed), 0);
    }
    assert_eq!(producer.reads.load(Ordering::Relaxed), 1);
    assert_eq!(store.get_agent(&agent.id).await.unwrap().unwrap(), agent);
}
