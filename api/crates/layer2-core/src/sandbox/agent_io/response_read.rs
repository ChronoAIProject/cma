use std::collections::BTreeMap;

use cma_conversation_domain::output_binding::{row_proves_dispatch, row_proves_turn};

use crate::ids::AgentResponseId;
use crate::resource_access::{
    ResourceAccessError, ResourceAccessStoreError, ResourceCapability, ResourceTarget,
};
use crate::sandbox::{
    AgentEventStreamAuthorization, AgentEventStreamHeader, AgentLogEntry, AgentLogKind,
    AgentOperationDelivery, AgentOperationKind, AgentReadError,
};

use super::*;

/// A response's safe durable acceptance state. Personal callers may also read
/// their submitted metadata; recipient history keeps that metadata private.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AgentResponseReading {
    #[serde(skip)]
    pub output_binding: Option<CommandOutputBinding>,
    pub deferred_failure_detail: Option<String>,
    pub command: CommandStatusView,
    pub metadata: BTreeMap<String, String>,
}

/// Original command coordinates required by a capture supplying turn output.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct CommandOutputBinding {
    pub agent_id: crate::AgentId,
    pub command_id: crate::ids::AgentCommandId,
    pub operation_sequence: u64,
    pub turn_sequence: u64,
    pub fenced_at: String,
    pub operation: AgentOperationKind,
}

impl CommandOutputBinding {
    pub fn from_record(record: &AdmittedAgentCommand) -> Option<Self> {
        let dispatch = record.work.dispatch.as_ref()?;
        Some(Self {
            agent_id: dispatch.claim.agent_id.clone(),
            command_id: dispatch.claim.command_id.clone(),
            operation_sequence: dispatch.operation_sequence,
            turn_sequence: dispatch.turn_sequence,
            fenced_at: dispatch.fenced_at.clone(),
            operation: record.receipt.envelope.command.kind(),
        })
    }

    pub fn verify(
        &self,
        fence: Option<&AgentLogEntry>,
        turn: Option<&AgentLogEntry>,
    ) -> Result<(), crate::sandbox::store::SandboxStoreError> {
        let origin = format!("command:{}", self.command_id);
        let dispatched = fence.is_some_and(|fence| {
            row_proves_dispatch(
                fence.agent_id == self.agent_id,
                fence.seq,
                self.operation_sequence,
                fence.appended_at == self.fenced_at,
                fence.kind
                    == AgentLogKind::OperationDeliveryChanged {
                        operation_sequence: self.operation_sequence,
                        operation: self.operation,
                        state: AgentOperationDelivery::DispatchFenced,
                    },
            )
        });
        let started = turn.is_some_and(|turn| {
            let (started, same_origin) = match &turn.kind {
                AgentLogKind::TurnStarted {
                    turn_sequence,
                    origin_key,
                    ..
                } => (Some(*turn_sequence), origin_key.as_deref() == Some(&origin)),
                _ => (None, false),
            };
            row_proves_turn(
                turn.agent_id == self.agent_id,
                turn.seq,
                started,
                self.turn_sequence,
                same_origin,
            )
        });
        if dispatched && started {
            Ok(())
        } else {
            Err(crate::sandbox::store::SandboxStoreError::CommandOutputMismatch)
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ObservedResponseReadError {
    #[error(transparent)]
    Command(#[from] CommandAdmissionError),
    #[error(transparent)]
    Header(#[from] AgentReadError),
}

impl AgentCommandService {
    fn receipt_reading(
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        record: &AdmittedAgentCommand,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        let response = receipt
            .response_id
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let reading = Self::reading(authorization, response, record)?;
        if reading.command.receipt != *receipt {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(reading)
    }

    // The caller must fence the result, including errors, before returning it.
    async fn read_receipt(
        &self,
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        replay_preflight: bool,
    ) -> Result<(AgentResponseReading, bool), CommandAdmissionError> {
        let (authorized, _, _) = authorization.resource();
        let capability = ResourceCapability::ViewHistory;
        self.with_authority_bound(authorized, capability, async {
            let (record, review_required) = self
                .store
                .get_command_for_read(&receipt.command_id)
                .await?
                .ok_or(CommandLedgerError::NotFound)?;
            let reading = Self::receipt_reading(authorization, receipt, &record)?;
            Ok::<_, CommandAdmissionError>((
                reading,
                review_required
                    || (replay_preflight && !self.store.response_source_matches(&record).await?),
            ))
        })
        .await?
    }

    /// Read the exact command binding and review disposition under current authority.
    pub async fn response_read_disposition(
        &self,
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        replay_preflight: bool,
    ) -> Result<(bool, Option<CommandOutputBinding>), CommandAdmissionError> {
        let (authorized, agent_id, _) = authorization.resource();
        let capability = ResourceCapability::ViewHistory;
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let result = self
            .read_receipt(authorization, receipt, replay_preflight)
            .await;
        self.with_authority_bound(
            authorized,
            capability,
            self.access
                .validate_read_result(authorized, &target, capability),
        )
        .await??;
        let (reading, review) = result?;
        Ok((review, reading.output_binding))
    }

    /// One current history snapshot fences the receipt and provides its log head.
    pub async fn response_for_receipt_stream(
        &self,
        reads: &crate::sandbox::AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        receipt: &CommandReceiptView,
        replay_preflight: bool,
    ) -> Result<(AgentResponseReading, AgentEventStreamHeader, bool), ObservedResponseReadError>
    {
        if authorization.is_personal_owner()
            && authorization.observing.is_none()
            && !replay_preflight
        {
            if let Some(read) = self
                .store
                .receipt_snapshot(&authorization.id, &receipt.command_id)
            {
                let (header, command) =
                    reads.personal_receipt_snapshot(authorization, read).await?;
                let command = command.map_err(CommandAdmissionError::from)?;
                let reading = Self::receipt_reading(authorization, receipt, &command.record)?;
                return Ok((reading, header, command.review_required));
            }
        }
        let result = self
            .read_receipt(authorization, receipt, replay_preflight)
            .await;
        let header = reads.current_event_stream_header(authorization).await?;
        let (reading, review) = result?;
        Ok((reading, header, review))
    }

    /// Observe under an existing nonrenewing history authorization. No request
    /// credential is retained by a stream and no poll renews its membership.
    pub async fn response_for_stream(
        &self,
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        let (authorized, agent_id, _) = authorization.resource();
        let capability = ResourceCapability::ViewHistory;
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let result = self
            .with_authority_bound(authorized, capability, self.store.get_response_command(id))
            .await;
        self.with_authority_bound(authorized, capability, async {
            let validate = || {
                self.access
                    .validate_read_result(authorized, &target, capability)
            };
            match validate().await {
                // An interrupted snapshot can recover within the original read
                // budget. Release still requires fresh authorization evidence.
                Err(ResourceAccessError::Store(ResourceAccessStoreError::Unavailable)) => {
                    validate().await
                }
                result => result,
            }
        })
        .await??;
        let record = result??.ok_or(CommandLedgerError::NotFound)?;
        Self::reading(authorization, id, &record)
    }
    /// Fresh cohorts can share source records while each subscriber retains its
    /// own current release fence and redaction. The same fresh snapshot that
    /// fences the command lookup supplies the current history header.
    pub async fn response_for_observed_stream(
        &self,
        reads: &crate::sandbox::AgentReadService,
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
    ) -> Result<(AgentResponseReading, AgentEventStreamHeader, bool), ObservedResponseReadError>
    {
        let record = reads.observed_command_unreleased(authorization, id).await;
        // Fence both the command result and its errors before exposing them.
        let header = reads.current_event_stream_header(authorization).await?;
        let record = record.map_err(|error| match error {
            AgentReadError::NotFound => CommandAdmissionError::Ledger(CommandLedgerError::NotFound),
            _ => CommandAdmissionError::Ledger(CommandLedgerError::Unavailable),
        })?;
        Ok((
            Self::reading(authorization, id, &record.record)?,
            header,
            record.review_required,
        ))
    }
    fn reading(
        authorization: &AgentEventStreamAuthorization,
        id: &AgentResponseId,
        record: &AdmittedAgentCommand,
    ) -> Result<AgentResponseReading, CommandAdmissionError> {
        let (authorized, agent_id, personal) = authorization.resource();
        let target = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        record.validate()?;
        if record.receipt.response_id.as_ref() != Some(id) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        if &record.receipt.envelope.agent_id != agent_id
            || record.receipt.envelope.owner
                != authorized
                    .snapshot
                    .scope(&target)
                    .map_err(ResourceAccessError::from)?
                    .owner
        {
            return Err(CommandLedgerError::NotFound.into());
        }
        let AgentCommand::Message { .. } = &record.receipt.envelope.command else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        Ok(AgentResponseReading {
            output_binding: CommandOutputBinding::from_record(record),
            deferred_failure_detail: record
                .receipt
                .envelope
                .continuation
                .as_ref()
                .and(record.work.dispatch.as_ref())
                .map(|dispatch| {
                    super::continuation_retry::deferred_detail(
                        &record.receipt.envelope,
                        dispatch.operation_sequence,
                        dispatch.turn_sequence,
                    )
                }),
            command: CommandStatusView::from_record(record),
            metadata: if personal || authorized.binding_authority().is_some() {
                record.receipt.envelope.response_metadata()
            } else {
                BTreeMap::new()
            },
        })
    }
}
