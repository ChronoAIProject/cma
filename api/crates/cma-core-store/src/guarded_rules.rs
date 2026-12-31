//! Bind the guarded lifecycle writes to the stored Agent and Sandbox fields.

use cma_kit_mongo::guarded::{LifecycleSchema, NestedGeneration};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("guarded_rules_spec.rs");

/// The lifecycle whose persisted generation authorized a metadata write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeGenerationField {
    AgentConversation,
    SandboxProvision,
}

/// Rule — A guarded write knows one generation field, the two generation paths of Agents and Sandboxes, and exactly three final statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(schema => ensures lifecycle_schema_rule(schema)))]
pub fn lifecycle_schema() -> LifecycleSchema {
    LifecycleSchema {
        generation: "runtime_generation",
        nested_generations: [
            "record.conversation.runtime_generation",
            "record.runtime.provision_generation",
        ],
        terminal: ["retired", "deleted", "removed"],
    }
}

/// Rule — An Agent write compares the conversation generation. A Sandbox write compares the provision generation.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures runtime_generation_rule(field, selected)))]
pub fn runtime_generation(field: RuntimeGenerationField) -> NestedGeneration {
    match field {
        RuntimeGenerationField::AgentConversation => NestedGeneration::First,
        RuntimeGenerationField::SandboxProvision => NestedGeneration::Second,
    }
}
