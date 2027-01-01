#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_linkage_spec.rs");

#[cfg(test)]
#[path = "inventory_linkage/tests.rs"]
mod tests;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentLink<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub turn: Option<u64>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AgentLink<'a> {
    pub agent: &'a str,
    pub owner: &'a str,
    pub turn: Option<u64>,
    pub generation: Option<u64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AgentRead<'a> {
    Missing,
    Quarantined,
    Unreadable,
    Live(AgentLink<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryLink {
    Missing,
    Quarantined,
    Unreadable,
    IdentityConflict,
    NoActiveTurn,
    DifferentActiveTurn,
    GenerationMissing,
    GenerationChanged,
    MatchingActiveTurn,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    inventory_linkage_rule(parent, agent, result),
))]
pub fn inventory_linkage(parent: &ParentLink<'_>, agent: &AgentRead<'_>) -> InventoryLink {
    let current = match agent {
        AgentRead::Missing => return InventoryLink::Missing,
        AgentRead::Quarantined => return InventoryLink::Quarantined,
        AgentRead::Unreadable => return InventoryLink::Unreadable,
        AgentRead::Live(current) => current,
    };
    if current.agent != parent.agent || current.owner != parent.owner {
        return InventoryLink::IdentityConflict;
    }
    if current.turn.is_none() {
        return InventoryLink::NoActiveTurn;
    }
    if current.turn != parent.turn {
        return InventoryLink::DifferentActiveTurn;
    }
    match (current.generation, parent.generation) {
        (Some(current), Some(saved)) if current == saved => InventoryLink::MatchingActiveTurn,
        (Some(_), Some(_)) => InventoryLink::GenerationChanged,
        _ => InventoryLink::GenerationMissing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
impl InventoryLink {
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        inventory_linkage_tag_rule(self, result),
    ))]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Missing => "agent_missing",
            Self::Quarantined => "agent_quarantined",
            Self::Unreadable => "agent_unreadable",
            Self::IdentityConflict => "agent_identity_conflict",
            Self::NoActiveTurn => "no_active_turn",
            Self::DifferentActiveTurn => "different_active_turn",
            Self::GenerationMissing => "generation_missing",
            Self::GenerationChanged => "generation_changed",
            Self::MatchingActiveTurn => "matching_active_turn",
        }
    }

    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
        inventory_linkage_observation_rule(self, result),
    ))]
    pub fn includes_observation(&self) -> bool {
        !matches!(
            self,
            Self::Missing | Self::Quarantined | Self::Unreadable | Self::IdentityConflict
        )
    }
}
