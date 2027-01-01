//! Withdraw one queued message on the caller's transaction, and the steps that its edit shares.

use std::future::Future;

use cma_kit_mongo::record_bson;
use layer2_core::{
    ids::AgentCommandId,
    resource_access::ResourcePolicyRecord,
    sandbox::{
        agent_io::{
            validate_command_reservation_policy, AdmittedAgentCommand, AgentResponseStatus,
            CommandAuthorizationAudit, CommandAuthorizationEffect, CommandLane, CommandLedgerError,
            CommandReservation, QueuedCancellationBinding, QueuedCancellationOutcome,
            QueuedCancellationReservation,
        },
        binding::BindingConversationAuthority,
        Agent, Sandbox,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use serde::{de::DeserializeOwned, Serialize};

use super::{
    lane_records, queued_resource_fences, records, worker_writes::CommandWriteEffects, ApplyError,
};
use crate::{
    command_control_resources::{self, Collections},
    sandbox_storage::agent_records::read_agent,
    work_schema::envelope::for_collection,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{
    lane_covers_source, prior_observation_holds, receipt_order, receipt_place, same_intent,
    source_superseded, withdrawal_observation, Observation,
};

const RECEIPT: &str = "queued_cancellation";

/// Steps of a queued edit or withdrawal whose owners are outside this crate.
/// Every one runs on the caller's transaction.
pub trait QueuedInputEffects: CommandWriteEffects {
    /// Fence the Channel conversation under which the caller acts.
    fn conversation_authority<'a>(
        &'a self,
        proof: Option<&'a BindingConversationAuthority>,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;

    fn policy_collection(&self) -> &str;

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, CommandLedgerError>;

    fn read_policy(&self, row: &Document) -> Result<ResourcePolicyRecord, CommandLedgerError>;

    /// The Agent update that hides output made before the withdrawal.
    fn withdrawal_update(&self, row: &Document, agent: &Agent, replay: bool) -> Option<Document>;
}

impl CoreStore {
    // formal: core — Withdraw one queued message, or confirm the withdrawal that the same request made before. | MongoDB driver and command ledger | Read the receipt, the observed Agent, the message and its lane in this order, fence the Agent and its parent, then write the message, the lane and the receipt. Every refusal is passed forward. Also decided by agent_commands::queued_cancellation::rules::same_intent, agent_commands::queued_cancellation::rules::withdrawal_observation. | agent_commands::queued_cancellation::rules::source_superseded
    pub async fn cancel_queued_response_in_session(
        &self,
        effects: &impl QueuedInputEffects,
        request: &QueuedCancellationReservation,
        session: &mut ClientSession,
    ) -> Result<QueuedCancellationOutcome, ApplyError> {
        let retained: Option<(_, QueuedCancellationBinding)> = self
            .retained_receipt(&request.command, RECEIPT, session)
            .await?;
        if let Some((record, binding)) = &retained {
            binding.validate(record)?;
            let requested = request
                .target
                .fingerprint(&request.command.envelope.agent_id)?;
            if !same_intent(&binding.request_fingerprint, &requested) {
                return Err(CommandLedgerError::IdempotencyConflict.into());
            }
        }
        let replay = retained.is_some();
        let (agent, parent, row) = self
            .observed_agent(effects, request, session, |agent, parent| {
                withdrawal_may_act(request, replay, agent, parent)
            })
            .await?
            .ok_or(CommandLedgerError::Conflict)?;
        if let Some((record, binding)) = retained {
            let response = self
                .read_command_in_session(&binding.target.source_command_id, session)
                .await?
                .ok_or(CommandLedgerError::Corrupt)?;
            let result = request.replay(record, Some(binding), response)?;
            let update = effects
                .withdrawal_update(&row, &agent, true)
                .ok_or(CommandLedgerError::Corrupt)?;
            self.fence_queued_resources(&agent, &parent, Some(update), session)
                .await?;
            return Ok(QueuedCancellationOutcome::Applied(Box::new(result)));
        }
        let mut response = self
            .read_command_in_session(&request.target.source_command_id, session)
            .await?
            .ok_or(CommandLedgerError::NotFound)?;
        request.validate_source(&agent, &response)?;
        if source_superseded(request.target.expected_command_revision, response.revision) {
            self.fence_superseded_source(&agent, &parent, &response, session)
                .await?;
            return Ok(QueuedCancellationOutcome::NotAdmitted);
        }
        let mut lane = self.source_lane(&agent, &response, session).await?;
        let revision = response.revision;
        request.cancel(&mut response, &mut lane)?;
        let record = receipt_record(&request.command, &agent, &mut lane)?;
        let result = request.bind(record, response)?;
        let update = effects
            .withdrawal_update(&row, &agent, false)
            .ok_or(CommandLedgerError::Corrupt)?;
        self.fence_queued_resources(&agent, &parent, Some(update), session)
            .await?;
        self.write_command_and_lane(effects, &result.response, revision, &lane, session)
            .await?;
        self.write_receipt(
            effects,
            &request.command,
            &result.record,
            (RECEIPT, &result.binding),
            session,
        )
        .await?;
        Ok(QueuedCancellationOutcome::Applied(Box::new(result)))
    }

    // formal: core — Require the receipt of the withdrawal that ended a message of a reopened Agent. | MongoDB driver and command ledger | Find the one receipt at the decided place and validate both records against its binding. | agent_commands::queued_cancellation::rules::receipt_place
    pub async fn require_withdrawal_receipt_in_session(
        &self,
        response: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let envelope = &response.receipt.envelope;
        let place = receipt_place(response.receipt.agent_order, response.revision)
            .ok_or(CommandLedgerError::Corrupt)?;
        let receipt = self
            .command_rows()
            .find_one(doc! {
                "agent_id": envelope.agent_id.as_str(),
                "status": "completed",
                "agent_order": {"$gt": place.after_order},
                "queued_cancellation.target.source_command_id": envelope.command_id.as_str(),
                "queued_cancellation.target.expected_command_revision": place.source_revision,
            })
            .session(session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let cancellation = records::read(&receipt)?;
        let effect: QueuedCancellationBinding =
            receipt_binding(&receipt, RECEIPT)?.ok_or(CommandLedgerError::Corrupt)?;
        effect.validate_response(&cancellation, response)?;
        Ok(())
    }

    /// A receipt of this key that belongs to another kind of request is a conflict.
    // formal: no decision — Read the receipt of one request key with its binding, and keep the first refusal of the record, its replay and the binding.
    pub(super) async fn retained_receipt<Binding: DeserializeOwned>(
        &self,
        command: &CommandReservation,
        field: &str,
        session: &mut ClientSession,
    ) -> Result<Option<(AdmittedAgentCommand, Binding)>, ApplyError> {
        let Some(row) = self
            .command_rows()
            .find_one(doc! { "scope": command.scope(), "key_sha256": &command.key_sha256 })
            .session(session)
            .await?
        else {
            return Ok(None);
        };
        let record = records::read(&row)?;
        command.replay(record.clone())?;
        let binding =
            receipt_binding(&row, field)?.ok_or(CommandLedgerError::IdempotencyConflict)?;
        Ok(Some((record, binding)))
    }

    // formal: no decision — Fence the conversation, read the Agent with its parent and policy, and keep the first refusal of identity and policy. An observation that no longer holds gives no Agent and is asked before the policy.
    pub(super) async fn observed_agent(
        &self,
        effects: &impl QueuedInputEffects,
        request: &QueuedCancellationReservation,
        session: &mut ClientSession,
        holds: impl FnOnce(&Agent, &Sandbox) -> bool + Send,
    ) -> Result<Option<(Agent, Sandbox, Document)>, ApplyError> {
        effects
            .conversation_authority(request.command.binding.as_ref(), session)
            .await?;
        let (agents, commands, sandboxes) = (self.agents(), self.command_rows(), self.sandboxes());
        let (row, agent, parent, policy, _) = command_control_resources::read(
            Collections {
                agents: &agents,
                sandboxes: sandboxes.name(),
                policies: effects.policy_collection(),
                commands: commands.name(),
            },
            &request.command.envelope.agent_id,
            None,
            session,
            |row| {
                read_agent(row, effects.agent_row_repairs())
                    .map_err(|_| CommandLedgerError::Corrupt)
            },
            |row| effects.read_sandbox(row),
        )
        .await?;
        request.validate_current_identity(&agent, &parent)?;
        if !holds(&agent, &parent) {
            return Ok(None);
        }
        let policy = policy
            .as_ref()
            .map(|row| effects.read_policy(row))
            .transpose()?;
        validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
        Ok(Some((agent, parent, row)))
    }

    // formal: no decision — Read one command on the supplied session; a missing row stays absent and an unreadable one keeps its refusal.
    pub(super) async fn read_command_in_session(
        &self,
        id: &AgentCommandId,
        session: &mut ClientSession,
    ) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
        Ok(self
            .command_rows()
            .find_one(doc! { "_id": id.as_str() })
            .session(session)
            .await?
            .as_ref()
            .map(records::read)
            .transpose()?)
    }

    // formal: core — Read the lane of a queued message and require that it gave out the message's order. | agent_commands::queued_cancellation::rules::lane_covers_source
    pub(super) async fn source_lane(
        &self,
        agent: &Agent,
        response: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<CommandLane, ApplyError> {
        let row = self
            .command_lanes()
            .find_one(doc! { "_id": agent.id.as_str() })
            .session(session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let lane = lane_records::read(&row, agent.id.as_str())?;
        if !lane_covers_source(lane.last_order, response.receipt.agent_order) {
            return Err(CommandLedgerError::Corrupt.into());
        }
        Ok(lane)
    }

    /// A committed source write excludes older in-flight cancellation or dispatch.
    /// The source revision can never return to the old intent.
    // formal: no decision — Fence the superseded message, then the Agent and its parent, and keep the first error.
    pub(super) async fn fence_superseded_source(
        &self,
        agent: &Agent,
        parent: &Sandbox,
        response: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.fence_queued_cancellation_source_in_session(response, session)
            .await?;
        self.fence_queued_resources(agent, parent, None, session)
            .await
    }

    // formal: no decision — Supply the owned collections and the work filter to the two resource fences.
    pub(super) async fn fence_queued_resources(
        &self,
        agent: &Agent,
        parent: &Sandbox,
        agent_update: Option<Document>,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        queued_resource_fences::resources(
            &self.agents(),
            &self.sandboxes(),
            agent,
            parent,
            agent_update,
            session,
            for_collection,
        )
        .await
    }

    // formal: no decision — Append the audit of the admission when the request brought one, then insert the receipt with its binding, and keep the first error.
    pub(super) async fn write_receipt(
        &self,
        effects: &impl QueuedInputEffects,
        command: &CommandReservation,
        record: &AdmittedAgentCommand,
        (field, binding): (&str, &(impl Serialize + Sync)),
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        if let Some(evidence) = &command.admission_audit {
            let audit = CommandAuthorizationAudit::new(
                record,
                CommandAuthorizationEffect::Admission,
                vec![evidence.clone()],
            )?;
            effects
                .audit_rows()
                .insert_one(effects.audit_document(&audit)?)
                .session(&mut *session)
                .await?;
        }
        let mut document = records::document(record)?;
        document.insert(
            field,
            record_bson(binding).map_err(|_| CommandLedgerError::Corrupt)?,
        );
        self.command_rows()
            .insert_one(document)
            .session(session)
            .await?;
        Ok(())
    }
}

// formal: core — Ask whether a withdrawal may act on the stored Agent, and on its earlier record when it is a replay. | command ledger | Compare the whole earlier Agent and its observation only when the first answer asks for it. Also decided by agent_commands::queued_cancellation::rules::prior_observation_holds. | agent_commands::queued_cancellation::rules::withdrawal_observation
fn withdrawal_may_act(
    request: &QueuedCancellationReservation,
    replay: bool,
    agent: &Agent,
    parent: &Sandbox,
) -> bool {
    match withdrawal_observation(
        request.withdrawal_observation_matches(agent, parent),
        replay,
        agent.conversation.active_turn.is_some(),
        request.observed_agent.revision,
        agent.revision,
    ) {
        Observation::Current => true,
        Observation::ComparePrior(revision) => {
            let mut prior = agent.clone();
            prior.revision = revision;
            prior_observation_holds(
                prior == *request.observed_agent,
                request.withdrawal_observation_matches(&prior, parent),
            )
        }
        Observation::Stale => false,
    }
}

/// Allocate the terminal receipt in the same lane value used for release;
/// writing a stale lane afterward would lose this order or a newer lease.
// formal: core — Give the completed receipt the next order of its lane. | agent_commands::queued_cancellation::rules::receipt_order
pub(super) fn receipt_record(
    command: &CommandReservation,
    agent: &Agent,
    lane: &mut CommandLane,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    lane.last_order = receipt_order(lane.last_order).ok_or(CommandLedgerError::Corrupt)?;
    let mut record = command.record(lane.last_order, agent.conversation.last_seq, None)?;
    record.status = AgentResponseStatus::Completed;
    Ok(record)
}

// formal: no decision — Decode the binding of one receipt; an absent one stays absent and an unreadable one is corruption.
fn receipt_binding<Binding: DeserializeOwned>(
    row: &Document,
    field: &str,
) -> Result<Option<Binding>, CommandLedgerError> {
    row.get(field)
        .map(|value| {
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()
}
