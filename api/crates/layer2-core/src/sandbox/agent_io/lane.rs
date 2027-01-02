use cma_operation_runner::fenced_timeout::turn_claim_rules::{
    turn_lane, TurnLaneAction, TurnLaneFacts,
};
use cma_operation_runner::fenced_timeout::turn_worker_rules::turn_queue_priority;
use cma_sandbox_domain::command_ledger::{permits_claim, ClaimIdentity};
use serde::{Deserialize, Serialize};

use crate::sandbox::{Agent, AgentStatus};
use crate::seconds_from_rfc3339;

use super::{
    AdmittedAgentCommand, AgentCommand, AgentResponseStatus, CommandClaim, CommandClaimRequest,
    CommandLease, CommandLedgerError,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandLane {
    pub last_order: u64,
    #[serde(default = "first_fence")]
    pub next_fence: u64,
    #[serde(default)]
    pub lease: Option<CommandLease>,
}

const fn first_fence() -> u64 {
    1
}

impl Default for CommandLane {
    fn default() -> Self {
        Self {
            last_order: 0,
            next_fence: 1,
            lease: None,
        }
    }
}

impl CommandLane {
    // formal: open — Project the retained clock and apply the lane plan through the command transaction. | command_ledger::plan_lane_claim
    pub fn claim(
        &mut self,
        command: &mut AdmittedAgentCommand,
        request: &CommandClaimRequest,
    ) -> Result<bool, CommandLedgerError> {
        let facts = TurnLaneFacts {
            agent: request.agent_id.as_str(),
            command: command.receipt.envelope.command_id.as_str(),
            holder: &request.holder,
            expiry: &request.expires_at,
            now: seconds_from_rfc3339(&request.now),
            expires_at: seconds_from_rfc3339(&request.expires_at),
            valid_holder: !request.holder.trim().is_empty()
                && request.holder.len() <= 256
                && !request.holder.chars().any(char::is_control),
            last_order: self.last_order,
            order: command.receipt.agent_order,
            lane_live: self
                .lease
                .as_ref()
                .is_some_and(|lease| lease.live_at(&request.now)),
            next_fence: self.next_fence,
            queued: command.status == AgentResponseStatus::Queued,
            expired: command.queue_expired(&request.now),
            deferred: !command.continuation_retry_delay(&request.now).is_zero(),
            dispatched: command.work.dispatch.is_some(),
            same_agent: command.receipt.envelope.agent_id == request.agent_id,
            command_live: command
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.live_at(&request.now)),
            revision: command.revision,
        };
        match turn_lane(facts) {
            TurnLaneAction::Invalid => Err(CommandLedgerError::Invalid),
            TurnLaneAction::Corrupt => Err(CommandLedgerError::Corrupt),
            TurnLaneAction::Busy => Ok(false),
            TurnLaneAction::Conflict => Err(CommandLedgerError::Conflict),
            TurnLaneAction::Write {
                agent,
                command: command_id,
                holder,
                expiry,
                fence,
                following_fence,
                revision,
            } => {
                let lease = CommandLease {
                    claim: CommandClaim {
                        agent_id: crate::AgentId(agent.to_owned()),
                        command_id: crate::ids::AgentCommandId(command_id.to_owned()),
                        holder: holder.to_owned(),
                        fence,
                    },
                    expires_at: expiry.to_owned(),
                };
                command.revision = revision;
                command.work.lease = Some(lease.clone());
                self.lease = Some(lease);
                self.next_fence = following_fence;
                Ok(true)
            }
        }
    }

    // formal: open — Interpret the stored lease timestamp and compare the projected identity. | command_ledger::permits_claim
    pub fn require_claim(&self, claim: &CommandClaim, now: &str) -> Result<(), CommandLedgerError> {
        if !self.lease.as_ref().is_some_and(|lease| {
            permits_claim(
                claim_identity(claim),
                claim_identity(&lease.claim),
                lease.live_at(now),
            )
        }) {
            return Err(CommandLedgerError::StaleClaim);
        }
        Ok(())
    }
}

// formal: open — Convert identifier types from the legacy store contract into borrowed fields. | stored_claim_identity
fn claim_identity(claim: &CommandClaim) -> ClaimIdentity<'_> {
    let CommandClaim {
        agent_id,
        command_id,
        holder,
        fence,
    } = claim;
    ClaimIdentity {
        agent: agent_id.as_str(),
        command: command_id.as_str(),
        holder,
        fence: *fence,
    }
}

impl AdmittedAgentCommand {
    pub fn predates_owner_restart(&self, agent: &Agent) -> bool {
        agent
            .work
            .pre_restart_command_order
            .is_some_and(|order| self.receipt.agent_order <= order)
    }

    /// Stable priority applies only to the message admitted with a targeted
    /// interruption. Existing ordinary queue positions remain unchanged.
    // formal: no decision — Return the original command and admission order through cma_operation_runner::fenced_timeout::turn_worker_rules::turn_queue_priority. Case preparation_rechecks_channel_and_interrupt_after_turn_without_aging
    pub fn queue_priority(&self) -> (u8, u64) {
        turn_queue_priority(&self.receipt.envelope.command, self.receipt.agent_order)
    }

    /// Deferred supplements and held Channel messages retain their original
    /// message position. Controls may still address an active turn.
    pub fn holds_message_order(&self, now: &str) -> bool {
        if self.awaiting_claim(now)
            && !self.queue_expired(now)
            && !self.continuation_retry_delay(now).is_zero()
        {
            return true;
        }
        self.status == AgentResponseStatus::WaitingAction
            && self.work.dispatch.is_none()
            && matches!(
                self.receipt.envelope.actor,
                super::AgentActor::Channel { .. }
            )
            && matches!(self.receipt.envelope.command, AgentCommand::Message { .. })
    }
}

/// Normal messages keep FIFO order while controls can address the active turn.
/// Expired or terminal-resource work is claimable only so it can be refused.
pub fn command_ready_for_claim(
    command: &AdmittedAgentCommand,
    agent: Option<&Agent>,
    now: &str,
) -> bool {
    if command.status != AgentResponseStatus::Queued
        || command.work.dispatch.is_some()
        || command
            .work
            .lease
            .as_ref()
            .is_some_and(|lease| lease.live_at(now))
    {
        return false;
    }
    let expired = seconds_from_rfc3339(now)
        .zip(seconds_from_rfc3339(&command.queue_deadline))
        .is_some_and(|(now, deadline)| now >= deadline);
    let Some(agent) = agent else { return true };
    if command.predates_owner_restart(agent) {
        return false;
    }
    if expired || !agent.status.is_live() || agent.requested_stop_reason.is_some() {
        return true;
    }
    if !command.continuation_retry_delay(now).is_zero() {
        return false;
    }
    if agent
        .conversation
        .operation
        .as_ref()
        .is_some_and(|operation| operation.blocks_dispatch())
    {
        return false;
    }
    match command.receipt.envelope.command {
        AgentCommand::Message { .. } => {
            !agent
                .conversation
                .turn_timeout
                .as_ref()
                .is_some_and(|timeout| timeout.blocks_dispatch())
                && agent.status == AgentStatus::Ready
                && (command.receipt.envelope.source.kind != super::AgentSourceKind::Onboarding
                    || agent.work.is_settled())
                && agent.conversation.active_turn.is_none()
                && agent
                    .conversation
                    .queued_messages
                    .iter()
                    .all(|message| message.state == crate::sandbox::QueuedMessageState::Delivered)
                && agent
                    .conversation
                    .first_message
                    .as_ref()
                    .is_none_or(|first| {
                        first.is_terminal() || super::is_bound_trigger_first(command, agent)
                    })
        }
        _ => true,
    }
}
