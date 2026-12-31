//! Classify the retained attribution of a conversation command.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("first_message_spec.rs");

use super::AgentSourceKind;
use cma_types::resource_access::ResourceActor;

// Rule — A command is a first message exactly when its actor is a Trigger or its source is Trigger or Onboarding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_message_rule(actor, source, result)))]
pub fn is_first_message(actor: &ResourceActor, source: AgentSourceKind) -> bool {
    matches!(actor, ResourceActor::Trigger { .. })
        || matches!(
            source,
            AgentSourceKind::Trigger | AgentSourceKind::Onboarding
        )
}
