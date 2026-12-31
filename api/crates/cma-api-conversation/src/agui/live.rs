use crate::replay_rules::{agui_live_kind, AguiLiveKind};
use layer2_core::sandbox::{AgentLiveDelivery, AgentLiveFragmentKind};
use serde_json::json;

use super::events::AguiEvent;

// formal: core — Preserve the source kind and keep live fragments unnumbered. | replay_rules::agui_live_kind
pub(super) fn project(fragment: AgentLiveDelivery) -> AguiEvent {
    AguiEvent {
        kind: agui_live_kind(match fragment.kind {
            AgentLiveFragmentKind::Message => AguiLiveKind::Message,
            AgentLiveFragmentKind::Thought => AguiLiveKind::Thought,
        }),
        thread_id: fragment.agent_id.to_string(),
        run_id: fragment.turn_sequence.to_string(),
        body: json!({"messageId": fragment.message_id, "delta": fragment.delta}),
        timestamp: None,
        seq: None,
        live: true,
    }
}
