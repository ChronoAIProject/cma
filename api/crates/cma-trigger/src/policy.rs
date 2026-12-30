use std::sync::Arc;

use crate::rules::project_launch_policy;
use crate::{LaunchPolicy, LaunchPolicySource};
use layer2_core::sandbox::task_experience::{TaskExperienceCapability, TaskExperiencePolicy};
use layer2_core::trigger_domain::LaunchServiceError;
use layer2_core::PlatformSettingsService;

const SETTINGS_UNAVAILABLE: &str = "platform settings are unavailable";

/// Translate every live platform-settings read into the Trigger launch policy.
pub struct LiveLaunchPolicy {
    settings: Arc<PlatformSettingsService>,
    task_experience: Arc<TaskExperiencePolicy>,
}

impl LiveLaunchPolicy {
    // formal: no decision — Store the supplied settings and task-experience service references.
    pub fn new(
        settings: Arc<PlatformSettingsService>,
        task_experience: Arc<TaskExperiencePolicy>,
    ) -> Self {
        Self {
            settings,
            task_experience,
        }
    }
}

#[async_trait::async_trait]
impl LaunchPolicySource for LiveLaunchPolicy {
    // Open proof obligation — Select the exact owner DesktopEnable capability. TaskExperiencePolicy::allows receives the caller owner and fixed DesktopEnable capability. The authority membership and concrete capability projection depend on legacy policy types without a verified contract. Boundary: policy_cases::machine_launch_admission_uses_desktop_capability_for_the_exact_owner.
    fn allows_machine(&self, owner: &layer2_core::SubjectId) -> bool {
        self.task_experience
            .allows(owner, TaskExperienceCapability::DesktopEnable)
    }

    // Open proof obligation — Read current policy or return its sanitized unavailability. project_launch_policy is verified. The async PlatformSettingsService::current result and sanitized typed unavailable mapping still need a complete result contract. Boundary: policy_cases::policy_projects_both_trigger_controls_exactly.
    async fn current_launch_policy(&self) -> Result<LaunchPolicy, LaunchServiceError> {
        let stored = self.settings.current().await.map_err(|error| {
            tracing::error!(error = %error, "could not read Trigger launch policy");
            LaunchServiceError::Unavailable(SETTINGS_UNAVAILABLE.into())
        })?;

        Ok(project_launch_policy(
            stored.settings.triggers.enabled,
            stored.settings.triggers.orchestration_paused,
            stored.settings.limits.visitor_max_launches_per_day,
        ))
    }
}
