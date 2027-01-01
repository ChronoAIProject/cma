//! Bind the provider advertisement and the frozen Agent grants to the Restart gate.
use layer2_core::{RuntimeCapabilities, RuntimeCapability};
use layer3_adapter::AdapterCapabilities;

use super::restart_capability_rules::restart_capabilities_cover;
use crate::review_rules::Capability;

// formal: blocked — Project each actual capability tag from the legacy set and the original provider advertisement. | RuntimeCapabilities set and AdapterCapabilities | restart_capabilities_cover | restart_attempt::restart_qualification_checks_every_required_capability
pub fn restart_receiver_supports(
    offered: AdapterCapabilities,
    required: &RuntimeCapabilities,
) -> bool {
    let required: Vec<_> = required
        .iter()
        .map(|capability| match capability {
            RuntimeCapability::Conversation => Capability::Conversation,
            RuntimeCapability::Snapshot => Capability::Snapshot,
            RuntimeCapability::Steer => Capability::Steer,
            RuntimeCapability::Interrupt => Capability::Interrupt,
            RuntimeCapability::Usage => Capability::Usage,
            RuntimeCapability::Resources => Capability::Resources,
        })
        .collect();
    restart_capabilities_cover(
        (
            offered.conversation,
            offered.snapshot,
            offered.steer,
            offered.interrupt,
            offered.usage,
            offered.resources,
        ),
        &required,
    )
}
