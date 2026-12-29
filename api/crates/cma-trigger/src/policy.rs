use std::sync::Arc;

use layer2_core::sandbox::task_experience::{TaskExperienceCapability, TaskExperiencePolicy};
use layer2_core::trigger_domain::{LaunchPolicy, LaunchPolicySource, LaunchServiceError};
use layer2_core::PlatformSettingsService;

const SETTINGS_UNAVAILABLE: &str = "platform settings are unavailable";

/// Translate every live platform-settings read into the Trigger launch policy.
pub(crate) struct LiveLaunchPolicy {
    settings: Arc<PlatformSettingsService>,
    task_experience: Arc<TaskExperiencePolicy>,
}

impl LiveLaunchPolicy {
    pub(crate) fn new(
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
    fn allows_machine(&self, owner: &layer2_core::SubjectId) -> bool {
        self.task_experience
            .allows(owner, TaskExperienceCapability::DesktopEnable)
    }

    async fn current_launch_policy(&self) -> Result<LaunchPolicy, LaunchServiceError> {
        let stored = self.settings.current().await.map_err(|error| {
            tracing::error!(error = %error, "could not read Trigger launch policy");
            LaunchServiceError::Unavailable(SETTINGS_UNAVAILABLE.into())
        })?;

        Ok(LaunchPolicy {
            enabled: stored.settings.triggers.enabled,
            orchestration_paused: stored.settings.triggers.orchestration_paused,
            visitor_launches_per_day: stored.settings.limits.visitor_max_launches_per_day,
        })
    }
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
