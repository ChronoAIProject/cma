#[cfg(any(test, feature = "test-support"))]
use super::live::AgentLiveFragment;
use super::live::AgentLiveFragmentKind;
use super::AgentMessageAssembly;
use crate::AgentId;
use cma_conversation_domain::live_fragment_text::live_fragment_suffix;

pub(super) enum LiveDelta<'a> {
    Message { start: usize },
    Thought(&'a str),
}

pub(super) struct PendingLiveFragment<'a> {
    pub(super) generation: u64,
    pub(super) turn: u64,
    pub(super) after_seq: u64,
    pub(super) delta: LiveDelta<'a>,
}

impl PendingLiveFragment<'_> {
    pub(super) fn view<'a>(
        &'a self,
        agent_id: &'a AgentId,
        assembly: &'a AgentMessageAssembly,
    ) -> Option<LiveFragmentRef<'a>> {
        let (kind, identity, delta) = match self.delta {
            LiveDelta::Message { start } => (
                AgentLiveFragmentKind::Message,
                &assembly.live_message,
                live_fragment_suffix(&assembly.content, start)?,
            ),
            LiveDelta::Thought(text) => {
                (AgentLiveFragmentKind::Thought, &assembly.live_thought, text)
            }
        };
        Some(LiveFragmentRef {
            agent_id,
            runtime_generation: self.generation,
            turn_sequence: self.turn,
            after_seq: self.after_seq,
            message_id: &identity.as_ref()?.id,
            kind,
            delta,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) struct LiveFragmentRef<'a> {
    pub(super) agent_id: &'a AgentId,
    pub(super) runtime_generation: u64,
    pub(super) turn_sequence: u64,
    pub(super) after_seq: u64,
    pub(super) message_id: &'a str,
    pub(super) kind: AgentLiveFragmentKind,
    pub(super) delta: &'a str,
}

#[cfg(any(test, feature = "test-support"))]
impl<'a> From<&'a AgentLiveFragment> for LiveFragmentRef<'a> {
    fn from(fragment: &'a AgentLiveFragment) -> Self {
        Self {
            agent_id: &fragment.agent_id,
            runtime_generation: fragment.runtime_generation,
            turn_sequence: fragment.turn_sequence,
            after_seq: fragment.after_seq,
            message_id: &fragment.message_id,
            kind: fragment.kind,
            delta: &fragment.delta,
        }
    }
}
