use super::*;
use crate::store::{
    agent_control_attempt::{Stage, FENCE_EFFECT},
    credit_admission_rules::{first_effect_credit, FirstEffectCredit},
    sandboxes::read_sandbox,
};
#[cfg(test)]
use cma_core_store::agent_control_transaction::restart_plan::retained_stream;
pub(in crate::store) use cma_core_store::agent_restart_dispatch::{
    PinnedRestartDispatch, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use cma_core_store::{
    agent_control_attempt::BodyError,
    agent_control_transaction::restart_pin::{self, PinSteps, RestartPin},
};
use layer3_adapter::wire::v4::RestartAgentRequest;
use layer3_adapter::AgentOpenRequest;
use mongodb::ClientSession;

const PIN_STEPS: PinSteps<MongoSandboxStore> = PinSteps {
    fence_effect: FENCE_EFFECT,
    check_credit: |store, agent, session| Box::pin(check_credit(store, agent, session)),
};

/// Judge a first effect by the standing that is stored already. Nothing is asked outside the transaction.
// formal: blocked — Judge the owner of the Sandbox, who has to own the Agent too, where a standing port is installed. | MongoDB driver, the row reader and the standing port | Cross-crate call from Core Store, which asks only before a first effect. store::credit_admission_rules::first_effect_credit decides about the port, the row and its owner. A row that was not read never lets an installed port pass. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::publication_tests::a_restricted_owner_pins_no_first_restart_effect
async fn check_credit(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<(), BodyError> {
    let installed = store.credit_standing().is_some();
    let mut row = None;
    if installed {
        let id = doc! {"_id": agent.sandbox_id.as_str()};
        row = store.sandboxes.find_one(id).session(&mut *session).await?;
    }
    let parent = row.as_ref().map(read_sandbox).transpose()?;
    let parent = parent
        .as_ref()
        .map(|parent| (parent, parent.owner.as_str()));
    match first_effect_credit(installed, parent, agent.owner.as_str()) {
        FirstEffectCredit::Unasked => Ok(()),
        FirstEffectCredit::MissingParent => Err(SandboxStoreError::NotFound.into()),
        FirstEffectCredit::ForeignParent => Err(SandboxStoreError::Conflict.into()),
        FirstEffectCredit::Check(parent) => {
            store.check_cached_credit(session, parent).await??;
            Ok(())
        }
    }
}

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
                    Box::pin(pin.write((store, store.core()), &PIN_STEPS, scope))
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
