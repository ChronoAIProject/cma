use super::*;

pub(super) struct BindingStore {
    pub(super) inner: Arc<InMemorySandboxStore>,
    pub(super) bind_after_response_reads: usize,
    pub(super) bound: AtomicBool,
    pub(super) review_required: AtomicBool,
    pub(super) source_matches: AtomicBool,
    pub(super) response_reads: AtomicUsize,
}

impl BindingStore {
    fn record(&self, mut record: AdmittedAgentCommand) -> AdmittedAgentCommand {
        if !self.bound.load(Ordering::SeqCst) {
            return record;
        }
        record.status = AgentResponseStatus::InProgress;
        record.work.dispatch = Some(CommandDispatch {
            claim: CommandClaim {
                agent_id: record.receipt.envelope.agent_id.clone(),
                command_id: record.receipt.envelope.command_id.clone(),
                holder: "indexed-test".into(),
                fence: 1,
            },
            operation_sequence: 1,
            turn_sequence: 3,
            runtime_generation: 1,
            fenced_at: AT.into(),
            delivery: layer2_core::sandbox::AgentOperationDelivery::DispatchFenced,
        });
        record
    }
}

#[async_trait]
impl AgentCommandStore for BindingStore {
    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.inner.reserve_command(request).await
    }

    async fn get_command(
        &self,
        id: &layer2_core::ids::AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let record = self.inner.get_command(id).await?;
        Ok(record.map(|record| self.record(record)))
    }

    async fn get_command_for_read(
        &self,
        id: &layer2_core::ids::AgentCommandId,
    ) -> Result<Option<(AdmittedAgentCommand, bool)>, CommandLedgerError> {
        Ok(self
            .get_command(id)
            .await?
            .map(|row| (row, self.review_required.load(Ordering::SeqCst))))
    }

    async fn response_source_matches(
        &self,
        _command: &AdmittedAgentCommand,
    ) -> Result<bool, CommandLedgerError> {
        Ok(self.source_matches.load(Ordering::SeqCst))
    }

    async fn get_response_command(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let record = self.inner.get_response_command(id).await?;
        if record.is_some()
            && self.response_reads.fetch_add(1, Ordering::SeqCst) + 1
                >= self.bind_after_response_reads
        {
            self.bound.store(true, Ordering::SeqCst);
        }
        Ok(record.map(|record| self.record(record)))
    }
}
