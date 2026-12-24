//! Definitions that move to `cma-platform`.

/// The exact Agent Profile revisions the cold Workspace pins, resolved in
/// Phase B so Phase C admits its roster with the parent publication.
pub(crate) struct PinnedAgents {
    pub(crate) capabilities: layer2_core::RuntimeCapabilities,
    pub(crate) revisions: Vec<layer2_core::profiles::AgentProfileRevision>,
}
