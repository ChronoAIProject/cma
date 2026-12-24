//! Definitions that move to `cma-pools`.

use super::*;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PreparedCreateLineage {
    pub(crate) reserved: WarmSandbox,
    pub(crate) ownership_operation: String,
    pub(crate) workspace_profile: WorkspaceProfileSnapshot,
    pub(crate) agent_profile: AgentProfileSnapshot,
}
