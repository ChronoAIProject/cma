use super::*;
use crate::store::agent_control_attempt::{Stage, FENCE_EFFECT};
use cma_core_store::agent_control_transaction::restart_pin::{self, RestartPin};
#[cfg(test)]
use cma_core_store::agent_control_transaction::restart_plan::retained_stream;
pub(in crate::store) use cma_core_store::agent_restart_dispatch::{
    PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use layer3_adapter::wire::v4::RestartAgentRequest;
use layer3_adapter::AgentOpenRequest;

impl MongoSandboxStore {
    pub(crate) async fn pin_scoped_restart_dispatch(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        attachment: AgentOpenRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        let pin = RestartPin::admitted(agent, lease, &request, &attachment)?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartDispatch,
                (self, &pin),
                |&(store, pin), scope| {
                    Box::pin(pin.write((store, store.core()), FENCE_EFFECT, scope))
                },
            )
            .await?;
        restart_pin::finish(self.core(), completion).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_conversation_store::checkpoint;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::sandbox::{store::AgentMessageCheckpoint, AgentUpdateOutcome};
    use layer3_adapter::RuntimeOutputSource;
    use mongodb::bson::Document;

    #[test]
    fn restart_collects_stream_only_from_the_retained_conversation_generation() {
        let mut agent = fixtures::agent();
        agent.conversation.conversation_id = Some("retained-conversation".into());
        agent.conversation.runtime_generation = Some(7);
        let stream = uuid::Uuid::parse_str("93111111-1111-4111-8111-111111111111").unwrap();
        let checkpoint = AgentMessageCheckpoint {
            version: 1,
            update_id: "93111111-1111-4111-8111-111111111112".into(),
            update_fingerprint: "a".repeat(64),
            native_conversation_id: "retained-conversation".into(),
            runtime_generation: 7,
            active_turn: None,
            after_seq: agent.conversation.last_seq,
            assembly: Default::default(),
            outcome: AgentUpdateOutcome {
                appended: vec![],
                turn_closed: false,
            },
            output: Some(RuntimeOutputSource {
                stream_id: stream.to_string(),
                cursor: 3,
                native_conversation_id: "retained-conversation".into(),
                payload_sha256: "b".repeat(64),
            }),
        };
        let mut row = Document::new();
        checkpoint::set_field(&mut row, &checkpoint).unwrap();
        assert_eq!(retained_stream(&row, &agent).unwrap(), Some(stream));
        agent.conversation.runtime_generation = Some(8);
        assert_eq!(retained_stream(&row, &agent).unwrap(), None);
        agent.conversation.runtime_generation = Some(7);
        agent.conversation.conversation_id = Some("replacement-conversation".into());
        assert_eq!(retained_stream(&row, &agent).unwrap(), None);
    }
}
