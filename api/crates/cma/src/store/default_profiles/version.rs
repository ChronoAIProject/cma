use layer2_core::{
    profiles::{AgentProfileRef, ProfileLocator, SandboxProfileRef, WorkspaceProfileRef},
    AgentProfileId, PlatformDefaults, SandboxProfileId, StoreError, WorkspaceProfileId,
    DEFAULT_AGENT_PROFILE_ID, DEFAULT_PROFILE_REVISION, DEFAULT_SANDBOX_PROFILE_ID,
    DEFAULT_WORKSPACE_PROFILE_ID,
};

#[derive(Clone, Copy)]
pub(in crate::store) enum DefaultProfileVersion {
    V2,
    V3,
}

impl DefaultProfileVersion {
    fn ids(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::V2 => (
                DEFAULT_AGENT_PROFILE_ID,
                DEFAULT_WORKSPACE_PROFILE_ID,
                DEFAULT_SANDBOX_PROFILE_ID,
            ),
            Self::V3 => ("agp_default_v3", "wkp_default_v3", "sbp_default_v3"),
        }
    }

    pub(in crate::store) fn defaults(self) -> PlatformDefaults {
        let (agent, workspace, sandbox) = self.ids();
        PlatformDefaults {
            agent_profile: AgentProfileRef::new(
                AgentProfileId(agent.into()),
                DEFAULT_PROFILE_REVISION,
            ),
            workspace_profile: WorkspaceProfileRef::new(
                WorkspaceProfileId(workspace.into()),
                DEFAULT_PROFILE_REVISION,
            ),
            sandbox_profile: SandboxProfileRef::new(
                SandboxProfileId(sandbox.into()),
                DEFAULT_PROFILE_REVISION,
            ),
        }
    }

    pub(super) fn referenced_by(self, defaults: &PlatformDefaults) -> bool {
        let (agent, workspace, sandbox) = self.ids();
        defaults.agent_profile.id.as_str() == agent
            || defaults.workspace_profile.id.as_str() == workspace
            || defaults.sandbox_profile.id.as_str() == sandbox
    }

    pub(in crate::store) fn owns(self, locator: &ProfileLocator) -> bool {
        let (agent, workspace, sandbox) = self.ids();
        match locator {
            ProfileLocator::Agent(id) => id.as_str() == agent,
            ProfileLocator::Workspace(id) => id.as_str() == workspace,
            ProfileLocator::Sandbox(id) => id.as_str() == sandbox,
        }
    }

    /// Custom and legacy defaults retain their current compatibility path.
    pub(in crate::store) fn selects_candidate(
        defaults: &PlatformDefaults,
    ) -> Result<bool, StoreError> {
        if !Self::V3.referenced_by(defaults) {
            return Ok(false);
        }
        if *defaults == Self::V3.defaults() {
            return Ok(true);
        }
        Err(StoreError::ReferenceUnavailable(
            "candidate defaults must select the complete published Profile set".into(),
        ))
    }
}
