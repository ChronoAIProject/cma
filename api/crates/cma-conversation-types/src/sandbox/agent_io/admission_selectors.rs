use super::{AgentCommand, AgentInputOrder, AgentSourceKind};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_selectors_spec.rs");

// Rule — An interactive follow-up has no continuation, comes from UI or API and is a Message ordered Append or InterruptAfterTurn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures interactive_followup_rule(continuation, source, command, result)))]
pub fn interactive_followup<P, C, M>(
    continuation: &Option<P>,
    source: AgentSourceKind,
    command: &AgentCommand<C, M>,
) -> bool {
    continuation.is_none()
        && matches!(
            source,
            AgentSourceKind::UserInterface | AgentSourceKind::Api
        )
        && matches!(
            command,
            AgentCommand::Message {
                order: AgentInputOrder::Append | AgentInputOrder::InterruptAfterTurn { .. },
                ..
            }
        )
}

// Rule — An ordinary append has no continuation, comes from UI or API and is an Append Message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_append_rule(continuation, source, command, result)))]
pub fn ordinary_append<P, C, M>(
    continuation: &Option<P>,
    source: AgentSourceKind,
    command: &AgentCommand<C, M>,
) -> bool {
    interactive_followup(continuation, source, command)
        && matches!(
            command,
            AgentCommand::Message {
                order: AgentInputOrder::Append,
                ..
            }
        )
}
