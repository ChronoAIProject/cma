use super::*;
use cma_conversation_service::agent_command_worker::AgentCommandWorker;
use cma_core_store::agent_command_store::AgentCommandStore;
use layer2_core::sandbox::agent_io::AdmissionReceipt;

pub(super) struct BoundFirstTask {
    receipt: AdmissionReceipt,
    worker: Arc<AgentCommandWorker>,
}

impl BoundFirstTask {
    pub(super) async fn open(
        harness: &Harness<MongoSandboxStore>,
        id: &AgentId,
        holder: &str,
    ) -> Self {
        let agent = harness.stored(id).await;
        let binding = agent
            .conversation
            .first_message
            .as_ref()
            .and_then(|message| message.common_binding.as_ref())
            .expect("public task admission must retain its first-turn binding");
        assert!(binding.is_onboarding());
        let receipt = binding.receipt();
        assert!(receipt.response_id.is_some());
        let command = harness
            .store
            .get_command(&receipt.envelope.command_id)
            .await
            .unwrap()
            .expect("the bound first task must have a durable command");
        assert_eq!(&command.receipt, receipt);

        let (_, context) = projection_components(harness, None).await;
        let worker = v2_tests::command_worker_for_live_registry(harness, context, holder);
        Self {
            receipt: receipt.clone(),
            worker,
        }
    }

    pub(super) fn receipt(&self) -> &AdmissionReceipt {
        &self.receipt
    }

    pub(super) async fn run(&self) {
        // Agent startup and command execution use independent scheduler slots.
        // The fixture's polling loop drives both without sleeping in either slot.
        self.worker
            .run_scheduled(&self.receipt.envelope.command_id)
            .await
            .unwrap();
    }
}
