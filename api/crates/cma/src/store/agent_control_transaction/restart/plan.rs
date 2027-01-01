use super::*;
use crate::store::agent_control_attempt::{Stage, FENCE_EFFECT};
use crate::store::{agent_control_receipt::stop_parts, agent_log_segments::capture};
pub(super) use cma_core_store::agent_control_transaction::restart_plan::retained_stream;
use cma_core_store::agent_control_transaction::{
    restart_pin::{self, RestartPin},
    restart_plan::{
        interrupted_places, interrupted_turn, plan_transition, qualify_source, RestartPlan,
    },
};
pub(in crate::store) use cma_core_store::agent_restart_dispatch::{
    PinnedRestartDispatch, ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM,
    PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use layer2_core::sandbox::AgentLogEntry;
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

/// Plan the Restart after reading the log entries that end an open first message.
pub(super) async fn plan(
    store: &MongoSandboxStore,
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<RestartPlan, ApplyError> {
    let agent = &current.agent;
    let source = qualify_source(current, request, stop_parts).map_err(ApplyError::Domain)?;
    let interrupted = match interrupted_places(agent).map_err(ApplyError::Domain)? {
        Some(places) => {
            let captured = capture::capture_transaction(store.logs(), agent, scope)
                .await
                .map_err(log_error)?;
            let entries = capture::points_transaction(store.logs(), &captured, &places, scope)
                .await
                .map_err(log_error)?;
            let [turn, ..] = places;
            Some(interrupted_turn(agent, turn, &entries).map_err(ApplyError::Domain)?)
        }
        None => None,
    };
    plan_transition(current, request, source, interrupted).map_err(ApplyError::Domain)
}

pub(super) async fn settle_historical_first_message(
    store: &MongoSandboxStore,
    current: &Agent,
    logs: &[AgentLogEntry],
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    crate::store::agent_commands::reconcile::settle_interrupted_first_message(
        store, current, logs, session,
    )
    .await
    .map_err(|error| match error {
        crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
        crate::store::agent_commands::ApplyError::Domain(_) => {
            ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled)
        }
    })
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
