use super::*;

pub(super) const COMMAND_ID: &str = "cmd_combined_fixture";

pub(super) struct BoundCommands(pub(super) Arc<InMemorySandboxStore>);
impl BoundCommands {
    fn bound(&self, mut command: AdmittedAgentCommand) -> AdmittedAgentCommand {
        command.status = AgentResponseStatus::InProgress;
        command.work.dispatch = Some(CommandDispatch {
            claim: CommandClaim {
                agent_id: command.receipt.envelope.agent_id.clone(),
                command_id: command.receipt.envelope.command_id.clone(),
                holder: "bound-output-test".into(),
                fence: 1,
            },
            operation_sequence: 3,
            turn_sequence: 4,
            runtime_generation: 1,
            fenced_at: AT.into(),
            delivery: layer2_core::sandbox::AgentOperationDelivery::DispatchFenced,
        });
        command
    }
}
#[async_trait]
impl AgentCommandStore for BoundCommands {
    async fn reserve_command(
        &self,
        mut request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        request.envelope.command_id = layer2_core::ids::AgentCommandId(COMMAND_ID.into());
        self.0.reserve_command(request).await
    }
    async fn get_command(
        &self,
        id: &layer2_core::ids::AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(self.0.get_command(id).await?.map(|c| self.bound(c)))
    }
    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        Ok(self
            .0
            .get_response_command(id)
            .await?
            .map(|c| self.bound(c)))
    }
}

pub(super) async fn make_bound(mut kinds: Vec<AgentLogKind>) -> IndexedFixture {
    kinds[0] = AgentLogKind::TurnStarted {
        turn_sequence: 4,
        origin_key: Some(format!("command:{COMMAND_ID}")),
        model: Some("execution-model".into()),
    };
    kinds.insert(
        0,
        AgentLogKind::OperationDeliveryChanged {
            operation_sequence: 3,
            operation: layer2_core::sandbox::AgentOperationKind::SendMessage,
            state: layer2_core::sandbox::AgentOperationDelivery::DispatchFenced,
        },
    );
    make_turn(kinds, 4).await
}
