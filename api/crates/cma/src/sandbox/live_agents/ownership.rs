use super::*;
use layer2_core::agent_ownership::{
    execution_authority, Authority, OwnershipCoordinator, OwnershipToken,
};

use super::input_rule::{
    live_input_observation, live_owner_observation, LiveInputObservation, LiveOwnerObservation,
    retained_input_action, usable_input, InputObservation, InputOwner, InputRequest,
    RetainedInputRead,
};

impl<'a> From<&'a OwnershipToken> for InputOwner<'a> {
    // formal: no decision — Copy the four fields of the ownership token into the rule input.
    fn from(token: &'a OwnershipToken) -> Self {
        Self {
            agent: token.agent_id.as_str(),
            instance: &token.instance_id,
            epoch: token.epoch,
            protocol: token.protocol,
        }
    }
}

impl RegistryEntry {
    // formal: no decision — Read exact liveness and owner state via sandbox::live_agents::input_rule::{usable_input, live_owner_observation}.
    pub(super) fn input_status(
        &self,
        conversation: &str,
        generation: u64,
        owner: Option<&OwnershipToken>,
        fence: Option<u64>,
        watermark: Option<&AuthorityWatermark>,
    ) -> InputStatus {
        let request = InputRequest {
            conversation,
            generation,
            owner: owner.map(InputOwner::from),
            fence,
        };
        let mut observed = InputObservation {
            conversation: &self.conversation_id,
            generation: self.runtime_generation,
            owner: self
                .manager_authority
                .as_ref()
                .map(|owner| InputOwner::from(&owner.token)),
            owner_current: None,
            published: self.published,
            recorder_running: !self.task.is_finished(),
            sender_open: !self.input.input.is_closed(),
            fence: self.authority_fence,
            watermark: watermark
                .map(|mark| (mark.runtime_generation, mark.authority_fence, mark.fenced)),
        };
        let current = match live_owner_observation(
            usable_input(&request, &observed),
            self.manager_authority.as_deref(),
        ) {
            LiveOwnerObservation::Keep(status) => return status,
            LiveOwnerObservation::LocalCurrent(current) => current,
            LiveOwnerObservation::Read(owner) => owner.is_current(),
        };
        observed.owner_current = Some(current);
        observed.recorder_running = !self.task.is_finished();
        observed.sender_open = !self.input.input.is_closed();
        usable_input(&request, &observed)
    }
}

impl LiveAgentRegistry {
    // formal: core — Forward the exact target observation's input result. | sandbox::live_agents::input_rule::usable_input
    pub(super) fn input_status(
        &self,
        target: &LiveAgentTarget,
        owner: Option<&OwnershipToken>,
        fence: Option<u64>,
    ) -> InputStatus {
        self.observe_input(target, owner, fence).0
    }

    // formal: no decision — Supply the original indexed entry and nonce or the staged lookup to sandbox::live_agents::input_rule::live_input_observation.
    pub(super) fn observe_input(
        &self,
        target: &LiveAgentTarget,
        owner: Option<&OwnershipToken>,
        fence: Option<u64>,
    ) -> (InputStatus, Option<u64>) {
        let state = self.lock();
        let observed = match state.entries.get(&target.agent_id) {
            Some(entry) => LiveInputObservation::Published {
                status: entry.input_status(
                    &target.conversation_id,
                    target.runtime_generation,
                    owner,
                    fence,
                    state.watermarks.get(&target.agent_id),
                ),
                nonce: entry.nonce,
            },
            None => LiveInputObservation::NoEntry {
                staged: state.staged.contains_key(&target.agent_id),
            },
        };
        live_input_observation(observed)
    }

    // formal: core — Observe the usable-input result for the exact requested attachment. | sandbox::live_agents::input_rule::usable_input
    pub(crate) fn owned_input_is_usable(
        &self,
        target: &LiveAgentTarget,
        owner: &OwnershipToken,
    ) -> bool {
        matches!(
            self.input_status(target, Some(owner), None),
            InputStatus::Usable
        )
    }

    // formal: core — Observe one exact attachment and its unfenced watermark under one lock. | sandbox::live_agents::input_rule::usable_input
    pub(crate) fn verified_input_status(
        &self,
        target: &LiveAgentTarget,
        owner: &OwnershipToken,
        fence: u64,
    ) -> InputStatus {
        self.input_status(target, Some(owner), Some(fence))
    }

    // formal: core — Carry the recorder's nonce only for a closed input. | sandbox::live_agents::input_rule::usable_input
    pub(crate) fn closed_input_recorder(
        &self,
        target: &LiveAgentTarget,
        owner: &OwnershipToken,
    ) -> Option<u64> {
        match self.observe_input(target, Some(owner), None) {
            (InputStatus::SenderClosed, nonce) => nonce,
            _ => None,
        }
    }

    // formal: core — Route the exact live input, its nonce before and after the durable read and the actual active turn. | sandbox::live_agents::input_rule::retained_input_action
    pub(crate) fn retained_input_action(
        &self,
        target: &LiveAgentTarget,
        owner: &OwnershipToken,
        fence: u64,
        closed_before_read: Option<u64>,
        active_turn: Option<u64>,
        control_turn: Option<u64>,
    ) -> RetainedInputAction {
        let (status, nonce) = self.observe_input(target, Some(owner), Some(fence));
        retained_input_action(
            status,
            nonce,
            RetainedInputRead::Snapshot(closed_before_read),
            active_turn,
            control_turn,
        )
    }

    // formal: core — Use the same input check for completed capacity work. The native proof checks active prompt identity before registering a new link. | sandbox::live_agents::input_rule::retained_input_action
    pub(crate) fn capacity_input_action(
        &self,
        target: &LiveAgentTarget,
        fence: u64,
        active_turn: Option<u64>,
        control_turn: Option<u64>,
    ) -> RetainedInputAction {
        let owner = execution_authority();
        let (status, nonce) = self.observe_input(
            target,
            owner.as_ref().map(|owner| &owner.token),
            Some(fence),
        );
        retained_input_action(
            status,
            nonce,
            RetainedInputRead::NativeProof,
            active_turn,
            control_turn,
        )
    }

    pub(crate) fn owned_target_is_recording(
        &self,
        target: &LiveAgentTarget,
        token: &OwnershipToken,
    ) -> bool {
        self.lock()
            .entries
            .get(&target.agent_id)
            .is_some_and(|entry| {
                entry.published
                    && !entry.task.is_finished()
                    && entry.conversation_id == target.conversation_id
                    && entry.runtime_generation == target.runtime_generation
                    && entry
                        .manager_authority
                        .as_ref()
                        .is_some_and(|owner| owner.token == *token && owner.is_current())
            })
    }

    pub(crate) fn install_ownership(&self, coordinator: Arc<OwnershipCoordinator>) {
        let _ = self.ownership.set(coordinator);
    }

    pub(super) fn attachment_owner(
        &self,
        id: &AgentId,
    ) -> Result<Option<Arc<Authority>>, LiveAgentRegistryError> {
        use cma_operation_runner::fenced_timeout::start_agent_registry::{
            registry_attach_owner, RegistryAttachOwner,
        };
        let coordinator = self.ownership.get();
        let member = coordinator.map(|coordinator| coordinator.instance_id.as_str());
        let (mut owner, mut current, mut ready) = (None, None, None);
        loop {
            let observed = owner.as_ref().map(|owner: &Option<Arc<Authority>>| {
                owner
                    .as_ref()
                    .map(|owner| super::authority::registry_owner_identity(&owner.token))
            });
            match registry_attach_owner(member, id.as_str(), observed, current, ready) {
                RegistryAttachOwner::Unowned => return Ok(None),
                RegistryAttachOwner::ReadAuthority => owner = Some(execution_authority()),
                RegistryAttachOwner::ReadCurrent => {
                    current = owner
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map(|owner| owner.is_current());
                }
                RegistryAttachOwner::ReadCoordinator => {
                    ready = coordinator.map(|coordinator| coordinator.is_ready());
                }
                RegistryAttachOwner::Owned => return Ok(owner.flatten()),
                RegistryAttachOwner::Stale => return Err(LiveAgentRegistryError::StaleGeneration),
            }
        }
    }

    /// Local cancellation does not publish a durable disconnect for a successor.
    pub(crate) fn detach_owner(&self, token: &OwnershipToken) {
        let mut state = self.lock();
        for staged in [false, true] {
            let entries = if staged {
                &mut state.staged
            } else {
                &mut state.entries
            };
            if entries.get(&token.agent_id).is_some_and(|entry| {
                entry
                    .manager_authority
                    .as_ref()
                    .is_some_and(|owner| owner.token == *token)
            }) {
                if let Some(entry) = entries.remove(&token.agent_id) {
                    entry.task.abort();
                }
            }
        }
    }
}
