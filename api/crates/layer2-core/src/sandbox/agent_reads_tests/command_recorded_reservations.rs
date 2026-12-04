use super::*;
use crate::sandbox::agent_io::{
    BeginFundingAdmission, FundingAdmissionAttempt, FundingRefusalReason,
};

pub(in super::super) struct RecordedReservations {
    pub(super) inner: Arc<InMemorySandboxStore>,
    pub(super) requests: Mutex<Vec<CommandReservation>>,
    pub(super) refusal: Option<CommandLedgerError>,
    pub(super) lost_reply: bool,
    pub(super) acknowledge_stale_abort: bool,
}

impl RecordedReservations {
    pub(super) fn new(inner: Arc<InMemorySandboxStore>) -> Self {
        Self {
            inner,
            requests: Mutex::new(Vec::new()),
            refusal: None,
            lost_reply: false,
            acknowledge_stale_abort: false,
        }
    }

    pub(in super::super) fn with_stale_abort(inner: Arc<InMemorySandboxStore>) -> Self {
        Self {
            acknowledge_stale_abort: true,
            ..Self::new(inner)
        }
    }

    async fn observed_stale_revision(&self, request: &CommandReservation) -> bool {
        let agent = self
            .inner
            .get_agent(&request.envelope.agent_id)
            .await
            .unwrap()
            .unwrap();
        let parent = self
            .inner
            .get_sandbox(&agent.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        agent.revision != request.expected_agent_revision
            || parent.revision != request.parent.expected_revision
    }
}

#[async_trait]
impl AgentCommandStore for RecordedReservations {
    async fn begin_funding_admission(
        &self,
        request: &CommandReservation,
    ) -> Result<BeginFundingAdmission, CommandLedgerError> {
        self.inner.begin_funding_admission(request).await
    }

    async fn refuse_funding_admission(
        &self,
        request: &CommandReservation,
        expected: &FundingAdmissionAttempt,
        reason: FundingRefusalReason,
    ) -> Result<FundingAdmissionAttempt, CommandLedgerError> {
        self.inner
            .refuse_funding_admission(request, expected, reason)
            .await
    }

    async fn recover_funding_admission(
        &self,
        request: &CommandReservation,
        expected: &FundingAdmissionAttempt,
    ) -> Result<(), CommandLedgerError> {
        self.inner
            .recover_funding_admission(request, expected)
            .await
    }

    async fn reserve_funded_command(
        &self,
        request: CommandReservation,
        expected: &FundingAdmissionAttempt,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve(request, Some(expected)).await
    }

    async fn reserve_command(
        &self,
        request: CommandReservation,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.reserve(request, None).await
    }
    async fn edit_queued_input(
        &self,
        request: QueuedInputReservation,
    ) -> Result<QueuedInputOutcome, CommandLedgerError> {
        self.inner.edit_queued_input(request).await
    }
    async fn get_command(
        &self,
        id: &AgentCommandId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_command(id).await
    }
    async fn get_response_command(
        &self,
        id: &AgentResponseId,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_response_command(id).await
    }
    async fn get_admitted_command(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        self.inner.get_admitted_command(scope, key_sha256).await
    }
}

impl RecordedReservations {
    async fn reserve(
        &self,
        request: CommandReservation,
        attempt: Option<&FundingAdmissionAttempt>,
    ) -> Result<CommandReservationResult, CommandLedgerError> {
        self.requests.lock().unwrap().push(request.clone());
        if let Some(error) = &self.refusal {
            return Err(error.clone());
        }
        if self.acknowledge_stale_abort
            && self.observed_stale_revision(&request).await
            && self
                .inner
                .get_admitted_command(&request.scope(), &request.key_sha256)
                .await
                .unwrap()
                .is_none()
        {
            // The fixture observed a stale revision before issuing any write
            // and found no earlier receipt to replay.
            return Err(CommandLedgerError::KnownAborted);
        }
        let result = match attempt {
            Some(attempt) => self.inner.reserve_funded_command(request, attempt).await?,
            None => self.inner.reserve_command(request).await?,
        };
        if self.lost_reply {
            Err(CommandLedgerError::Unavailable)
        } else {
            Ok(result)
        }
    }
}
