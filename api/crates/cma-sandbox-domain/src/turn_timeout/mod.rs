//! Durable service deadlines are independent of runtime completion receipts.
use serde::{Deserialize, Serialize};

use crate::status::AgentStatus;
use crate::typed_failure::TypedFailure;
use cma_runtime_wire::prompt_identity::PromptIdentity;
use cma_types::{ids::AgentCommandId, AgentId};
pub mod approval;
pub mod approval_checks;
pub mod identity;
pub mod state;
pub mod stored_forms;

use identity::{
    active_timeout_turn, same_incarnation, timeout_binding_valid, AgentIncarnation, ObservedTurn,
    TimeoutDispatch, TimeoutTurn,
};
use state::{
    admitted_approval, admitted_timeout, approval_for_change, expired_timeout,
    state_after_approval_change, state_after_resolution, superseded_timeout,
    timeout_blocks_dispatch, timeout_failure, timeout_state_valid, TimeoutDisposition,
    TimeoutState,
};
pub use state::{TimeoutEffectState, TurnTimeoutCause, TurnTimeoutError};

#[cfg(test)]
mod clock_tests;
#[cfg(test)]
mod tests;

/// The retained Agent observations needed to match a turn timeout.
#[derive(Clone, Copy)]
pub struct TurnTimeoutAgentView<'a> {
    pub id: &'a AgentId,
    pub creation_key: &'a str,
    pub creation_fingerprint: &'a str,
    pub active_turn: Option<u64>,
    pub runtime_generation: Option<u64>,
    pub conversation_id: Option<&'a str>,
    pub status: AgentStatus,
    pub stop_requested: bool,
}

impl<'a> TurnTimeoutAgentView<'a> {
    // formal: no decision — Borrow the three observed incarnation fields.
    fn incarnation(self) -> AgentIncarnation<'a> {
        AgentIncarnation {
            agent_id: self.id.as_str(),
            creation_key: self.creation_key,
            creation_fingerprint: self.creation_fingerprint,
        }
    }
}

pub trait TurnTimeoutAgent {
    fn timeout_agent(&self) -> TurnTimeoutAgentView<'_>;
}

/// Immutable execution identity captured before the corresponding dispatch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnTimeoutBinding {
    pub agent_id: AgentId,
    pub creation_key: String,
    pub creation_fingerprint: String,
    pub command_id: AgentCommandId,
    pub turn_sequence: u64,
    pub operation_sequence: u64,
    pub runtime_generation: u64,
    pub runtime_boot: String,
    pub conversation_id: String,
    pub prompt_id: String,
}

impl TurnTimeoutBinding {
    // formal: core — Check the bound identity, counters and digests, and the prompt of this turn. | turn_timeout::identity::timeout_binding_valid
    pub fn validate(&self) -> Result<(), TurnTimeoutError> {
        let prompt = PromptIdentity::new(
            &self.conversation_id,
            self.runtime_generation,
            self.turn_sequence,
        );
        let dispatch = TimeoutDispatch {
            command_id: self.command_id.as_str(),
            operation_sequence: self.operation_sequence,
            runtime_boot: &self.runtime_boot,
            prompt_id: &self.prompt_id,
        };
        if !timeout_binding_valid(self.incarnation(), self.turn(), dispatch, prompt.as_str()) {
            return Err(TurnTimeoutError::Invalid);
        }
        Ok(())
    }

    // formal: core — Compare the bound Agent with the retained one. | turn_timeout::identity::same_incarnation
    pub fn matches_incarnation(&self, agent: &impl TurnTimeoutAgent) -> bool {
        same_incarnation(self.incarnation(), agent.timeout_agent().incarnation())
    }

    // formal: core — Compare the bound turn with the turn that the Agent runs now. | turn_timeout::identity::active_timeout_turn
    pub fn matches_active_turn(&self, agent: &impl TurnTimeoutAgent) -> bool {
        let agent = agent.timeout_agent();
        let observed = ObservedTurn {
            active_turn: agent.active_turn,
            runtime_generation: agent.runtime_generation,
            conversation_id: agent.conversation_id,
            status: agent.status,
            stop_requested: agent.stop_requested,
        };
        active_timeout_turn(
            self.incarnation(),
            self.turn(),
            agent.incarnation(),
            observed,
        )
    }

    // formal: no decision — Borrow the three bound incarnation fields.
    fn incarnation(&self) -> AgentIncarnation<'_> {
        AgentIncarnation {
            agent_id: self.agent_id.as_str(),
            creation_key: &self.creation_key,
            creation_fingerprint: &self.creation_fingerprint,
        }
    }

    // formal: no decision — Borrow the bound turn.
    fn turn(&self) -> TimeoutTurn<'_> {
        TimeoutTurn {
            turn_sequence: self.turn_sequence,
            runtime_generation: self.runtime_generation,
            conversation_id: &self.conversation_id,
        }
    }
}

impl TurnTimeoutCause {
    // formal: core — Copy the class and the explanation of this cause. | turn_timeout::state::timeout_failure
    pub fn failure(self) -> TypedFailure {
        let (class, detail) = timeout_failure(self);
        TypedFailure {
            class: class.into(),
            detail: detail.into(),
        }
    }
}

/// Stored with the turn before any worker attempts terminal publication.
/// Disabling admission does not remove this obligation or its reuse fence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnTimeout {
    version: u32,
    binding: TurnTimeoutBinding,
    action_id: String,
    cause: TurnTimeoutCause,
    revision: u64,
    waiting_since_ms: i64,
    deadline_at_ms: i64,
    observed_at_ms: i64,
    disposition: TimeoutDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    approval: Option<approval::ApprovalBudget>,
}

impl TurnTimeout {
    /// The caller chooses a deadline under a separately admitted policy. Silence
    /// alone cannot authorize the ApprovalBudget cause.
    // formal: core — Store the initial timeout and check it. | turn_timeout::state::admitted_timeout
    pub fn admit_timeout(
        binding: TurnTimeoutBinding,
        action_id: String,
        cause: TurnTimeoutCause,
        waiting_since_ms: i64,
        deadline_at_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        let state = admitted_timeout(cause, waiting_since_ms, deadline_at_ms);
        Self::store(binding, action_id, state, None)
    }

    // formal: core — Write the decided state under version 1 and check the whole timeout. | turn_timeout::state::timeout_state_valid
    fn store(
        binding: TurnTimeoutBinding,
        action_id: String,
        state: TimeoutState,
        approval: Option<approval::ApprovalBudget>,
    ) -> Result<Self, TurnTimeoutError> {
        let value = Self {
            version: 1,
            binding,
            action_id,
            cause: state.cause,
            revision: state.revision,
            waiting_since_ms: state.waiting_since_ms,
            deadline_at_ms: state.deadline_at_ms,
            observed_at_ms: state.observed_at_ms,
            disposition: state.disposition,
            approval,
        };
        value.validate()?;
        Ok(value)
    }

    // formal: core — Keep the identity, write the decided state and check the whole timeout. | turn_timeout::state::timeout_state_valid
    fn successor(
        &self,
        state: TimeoutState,
        approval: Option<approval::ApprovalBudget>,
    ) -> Result<Self, TurnTimeoutError> {
        Self::store(
            self.binding.clone(),
            self.action_id.clone(),
            state,
            approval,
        )
    }

    // formal: no decision — Copy the stored facts that decide a transition.
    fn state(&self) -> TimeoutState {
        TimeoutState {
            cause: self.cause,
            revision: self.revision,
            waiting_since_ms: self.waiting_since_ms,
            deadline_at_ms: self.deadline_at_ms,
            observed_at_ms: self.observed_at_ms,
            disposition: self.disposition,
        }
    }

    // formal: core — Check the binding and the approval budget, then the stored state with both. | turn_timeout::state::timeout_state_valid
    pub fn validate(&self) -> Result<(), TurnTimeoutError> {
        self.binding.validate()?;
        let window = match &self.approval {
            Some(approval) => {
                approval.validate()?;
                Some(approval.window())
            }
            None => None,
        };
        let uuid_action = uuid::Uuid::parse_str(&self.action_id).is_ok();
        if !timeout_state_valid(self.state(), self.version, uuid_action, window) {
            return Err(TurnTimeoutError::Invalid);
        }
        Ok(())
    }

    // formal: no decision — Read the stored binding.
    pub fn binding(&self) -> &TurnTimeoutBinding {
        &self.binding
    }
    // formal: no decision — Read the stored action ID.
    pub fn action_id(&self) -> &str {
        &self.action_id
    }
    // formal: no decision — Read the stored revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }
    // formal: no decision — Read the stored cause.
    pub fn cause(&self) -> TurnTimeoutCause {
        self.cause
    }
    // formal: no decision — Read the stored start of the wait.
    pub fn waiting_since_ms(&self) -> i64 {
        self.waiting_since_ms
    }
    // formal: no decision — Read the stored deadline.
    pub fn deadline_at_ms(&self) -> i64 {
        self.deadline_at_ms
    }
    // formal: core — Read whether the stored timeout can fire. | turn_timeout::state::TimeoutDisposition::is_armed
    pub fn is_armed(&self) -> bool {
        self.disposition.is_armed()
    }
    // formal: core — Read whether the stored timeout is still open. | turn_timeout::state::TimeoutDisposition::is_open
    pub fn is_open(&self) -> bool {
        self.disposition.is_open()
    }
    // formal: core — Give the rule the stored disposition and the number of retained operations. | turn_timeout::state::timeout_blocks_dispatch
    pub fn blocks_dispatch(&self) -> bool {
        let operations = self
            .approval
            .as_ref()
            .map(approval::ApprovalBudget::operation_count);
        timeout_blocks_dispatch(self.disposition, operations)
    }

    /// This transition is committed together with the turn terminal. It changes
    /// no remote effect knowledge and creates no runtime acknowledgement.
    // formal: core — Check the stored timeout, expire it and check the result. | turn_timeout::state::expired_timeout
    pub fn expire(&self, expected_revision: u64, now_ms: i64) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let state = expired_timeout(self.state(), expected_revision, now_ms)?;
        self.successor(state, self.approval.clone())
    }

    /// Only a winning original-turn result/control can disarm the deadline.
    /// A terminal policy decision cannot be superseded by a late result.
    // formal: core — Check the stored timeout, supersede it and check the result. | turn_timeout::state::superseded_timeout
    pub fn supersede(&self, expected_revision: u64) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let state = superseded_timeout(self.state(), expected_revision)?;
        self.successor(state, self.approval.clone())
    }

    // formal: core — Store the initial approval timeout with its budget and check both. | turn_timeout::state::admitted_approval
    pub fn admit_approval(
        binding: TurnTimeoutBinding,
        action_id: String,
        limits: approval::ApprovalLimits,
        clock: approval::ApprovalClockBounds,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        let budget = approval::ApprovalBudget::admit_budget(limits, clock, now_ms)?;
        Self::store(binding, action_id, admitted_approval(now_ms), Some(budget))
    }

    // formal: core — Give the expected revision and the retained budget to the rule, then register the operation. | turn_timeout::state::approval_for_change
    pub fn register_approval_operation(
        &self,
        expected_revision: u64,
        binding: approval::ApprovalOperationBinding,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let approval =
            approval_for_change(self.state(), expected_revision, self.approval.as_ref())?;
        self.with_approval(approval.register(binding, now_ms)?, now_ms)
    }

    // formal: core — Give the expected revision and the retained budget to the rule, then record the pending wait. | turn_timeout::state::approval_for_change
    pub fn observe_pending_approval(
        &self,
        expected_revision: u64,
        receipt: &approval::PendingApprovalReceipt,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let approval =
            approval_for_change(self.state(), expected_revision, self.approval.as_ref())?;
        self.with_approval(approval.pending(receipt, now_ms)?, now_ms)
    }

    // formal: core — Record the resolution in the budget, then take the state that it leads to. | turn_timeout::state::state_after_resolution
    pub fn observe_approval_resolution(
        &self,
        expected_revision: u64,
        receipt: &approval::ResolvedApprovalReceipt,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        self.validate()?;
        let approval =
            approval_for_change(self.state(), expected_revision, self.approval.as_ref())?;
        let settled = self.with_approval(approval.resolve(receipt, now_ms)?, now_ms)?;
        let state = state_after_resolution(settled.state(), receipt.resolution);
        settled.successor(state, settled.approval.clone())
    }

    // formal: core — Take the state that the changed budget leads to and check the result. | turn_timeout::state::state_after_approval_change
    fn with_approval(
        &self,
        approval: approval::ApprovalBudget,
        now_ms: i64,
    ) -> Result<Self, TurnTimeoutError> {
        let same_budget = self.approval.as_ref() == Some(&approval);
        let state =
            state_after_approval_change(self.state(), same_budget, approval.window(), now_ms)?;
        self.successor(state, Some(approval))
    }
}
