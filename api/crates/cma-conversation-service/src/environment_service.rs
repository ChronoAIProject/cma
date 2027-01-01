use crate::{
    browser_service::AgentBrowserService,
    environment_observation::ObservationCache,
    environment_rules::{EnvironmentHome, MountedHome, environment_home, environment_retry_delay, environment_writable},
};
use layer2_core::{
    AgentId, Caller,
    resource_access::{AccessPurpose, CallerContext, ResourceAccessError, ResourceCapability},
    sandbox::{
        SandboxStatus,
        agent_filesystem::{AgentFileError, AgentFileService},
    },
};
use std::{sync::Arc, time::SystemTime};

pub struct AgentEnvironmentService {
    pub(crate) files: Arc<AgentFileService>,
    pub(crate) environment_cache: Option<Arc<ObservationCache>>,
}

impl AgentEnvironmentService {
    // formal: no decision — Build the original foreground service with no observation cache.
    pub fn foreground(files: Arc<AgentFileService>) -> Arc<Self> {
        Arc::new(Self {
            files,
            environment_cache: None,
        })
    }

    // formal: no decision — Build the original configured background observation cache.
    pub fn background(files: Arc<AgentFileService>) -> Arc<Self> {
        Arc::new(Self {
            files,
            environment_cache: Some(Arc::new(ObservationCache::new())),
        })
    }

    // formal: no decision — Borrow the shared Agent file effects for browser requests.
    pub fn browser(&self) -> AgentBrowserService<'_> {
        AgentBrowserService::new(&self.files)
    }
    // formal: core — Resolve authorized object state, read its browser observations and revalidate the same capabilities before publication. | crate::environment_rules::environment_home
    pub async fn environment(
        self: &Arc<Self>,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
    ) -> Result<layer2_core::sandbox::agent_environment::AgentEnvironment, AgentFileError> {
        use layer2_core::sandbox::agent_environment::{
            AgentEnvironment, EnvironmentAvailability as State, EnvironmentFeature,
        };
        let effects = self.files.browser_effects();
        let authorized = Arc::new(
            effects
                .authorize(
                    caller,
                    context,
                    credential,
                    agent_id,
                    ResourceCapability::ViewDetails,
                    AccessPurpose::Read,
                )
                .await?,
        );
        let sandbox = &authorized.snapshot.lineage.sandbox;
        let permissions: Vec<_> = authorized.decision.capabilities().collect();
        let view_files = authorized.decision.allows(ResourceCapability::ViewFiles);
        let active = sandbox.status == SandboxStatus::Active;
        let home = environment_home(view_files, active, None);
        let home = if home == EnvironmentHome::CheckMount {
            let mount = match effects.mounted_home(sandbox, agent_id) {
                Ok(()) => MountedHome::Available,
                Err(AgentFileError::Unsupported) => MountedHome::Unsupported,
                Err(_) => MountedHome::Unavailable,
            };
            environment_home(view_files, active, Some(mount))
        } else {
            home
        };
        let (state, reason) = match home {
            EnvironmentHome::Forbidden => (State::Forbidden, "view_files_required"),
            EnvironmentHome::Inactive => (State::NotEnabled, "runtime_not_active"),
            EnvironmentHome::Record(MountedHome::Available) => {
                (State::Available, "authorized_mounted_home")
            }
            EnvironmentHome::Record(MountedHome::Unsupported) => {
                (State::Unsupported, "mounted_home_unsupported")
            }
            EnvironmentHome::Record(MountedHome::Unavailable) => {
                (State::TemporarilyUnavailable, "runtime_not_ready")
            }
            EnvironmentHome::CheckMount => unreachable!("mount was observed"),
        };
        let mutation = environment_writable(home, None)
            .is_none()
            .then(|| effects.can_modify_home(&authorized, &caller.subject));
        let writable = environment_writable(home, mutation) == Some(true);
        let history = authorized.decision.allows(ResourceCapability::ViewHistory);
        let (browser, control, pending) = if self.environment_cache.is_some() {
            self.environment_features(authorized.clone(), agent_id, &caller.subject)
                .await?
        } else {
            let browser = self
                .browser()
                .browser_feature(&authorized, agent_id)
                .await?;
            let control = self
                .browser()
                .browser_control_feature(&authorized, agent_id, &browser)
                .await?;
            (browser, control, false)
        };
        for capability in permissions {
            authorized
                .decision
                .require(capability)
                .map_err(ResourceAccessError::from)?;
        }
        let revalidate_at = if pending {
            use sha2::Digest as _;
            // Spread retries across Agents; readiness never extends the grant.
            let digest_byte = sha2::Sha256::digest(agent_id.as_str().as_bytes())[0];
            let retry = SystemTime::now()
                + std::time::Duration::from_secs(environment_retry_delay(digest_byte));
            Some(
                authorized
                    .decision
                    .revalidate_at
                    .map_or(retry, |at| at.min(retry)),
            )
        } else {
            authorized.decision.revalidate_at
        };
        Ok(AgentEnvironment {
            agent_id: agent_id.to_string(),
            policy_revision: authorized.snapshot.fence().policy_revision,
            runtime_incarnation: AgentEnvironment::incarnation(agent_id, sandbox),
            revalidate_at: revalidate_at.map(layer2_core::rfc3339_at),
            access_revalidate_at: authorized
                .decision
                .revalidate_at
                .map(layer2_core::rfc3339_at),
            files: EnvironmentFeature {
                state,
                reason,
                scope: "mounted_home",
                writable,
            },
            operation_output: EnvironmentFeature::history(history, "recorded_output_only"),
            browser,
            replay: EnvironmentFeature::history(history, "operation_records_only"),
            control,
        })
    }
}

impl AgentEnvironmentService {
    // formal: no decision — Borrow the original Agent file service for its existing routes.
    pub fn files(&self) -> &Arc<AgentFileService> {
        &self.files
    }
}

#[async_trait::async_trait]
impl layer2_core::sandbox::agent_environment::computer_recovery::ComputerRecoveryBrowserProbe
    for AgentEnvironmentService
{
    // formal: no decision — Forward the authorized Sandbox and Agent to the same browser probe.
    async fn browser_feature(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        id: &AgentId,
    ) -> layer2_core::sandbox::agent_environment::EnvironmentFeature {
        self.browser().observe_browser_feature(sandbox, id).await
    }

    // formal: no decision — Forward the current controlled Browser observation.
    async fn browser_control_feature(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        id: &AgentId,
    ) -> Result<layer2_core::sandbox::agent_environment::EnvironmentFeature, AgentFileError> {
        self.browser().observe_control_feature(sandbox, id).await
    }
}
