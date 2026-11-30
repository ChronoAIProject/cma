//! Live policy evidence for automatic changes to an owned Sandbox image.

use super::{Sandbox, SandboxEventKind, SandboxModelError, SandboxReviveCause, SandboxStatus};
use crate::{seconds_from_rfc3339, StoredPlatformSettings};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomaticRuntimeUpdatePolicy {
    revision: u64,
    enabled_revision: u64,
    enabled_since: String,
}

impl AutomaticRuntimeUpdatePolicy {
    pub fn from_settings(settings: &StoredPlatformSettings) -> Option<Self> {
        let (enabled_revision, enabled_since) = settings
            .settings
            .runtime_updates
            .enablement(settings.revision)?;
        Some(Self {
            revision: settings.revision,
            enabled_revision,
            enabled_since: enabled_since.into(),
        })
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn enabled_revision(&self) -> u64 {
        self.enabled_revision
    }

    pub fn enabled_at(&self, at: &str) -> bool {
        seconds_from_rfc3339(at)
            .zip(seconds_from_rfc3339(&self.enabled_since))
            .is_some_and(|(at, since)| at >= since)
    }

    pub fn enabled_since(&self) -> &str {
        &self.enabled_since
    }

    pub fn covers(&self, request: &super::SandboxRuntimeUpdateRequest, at: &str) -> bool {
        request.automatic
            && request.automatic_enabled_revision == Some(self.enabled_revision)
            && self.enabled_at(&request.requested_at)
            && self.enabled_at(at)
    }

    pub fn admits(&self, request: &super::SandboxRuntimeUpdateRequest, at: &str) -> bool {
        request.automatic_policy_revision == Some(self.revision) && self.covers(request, at)
    }

    pub(super) fn record_admission(&self, request: &mut super::SandboxRuntimeUpdateRequest) {
        request.automatic_enabled_revision = Some(self.enabled_revision);
        request.automatic_policy_revision = Some(self.revision);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomaticRuntimeUpdateTarget {
    image: String,
    policy: AutomaticRuntimeUpdatePolicy,
}

impl AutomaticRuntimeUpdateTarget {
    pub fn for_resume(
        sandbox: &Sandbox,
        image: &str,
        at: &str,
        policy: AutomaticRuntimeUpdatePolicy,
    ) -> Option<Self> {
        (sandbox.status == SandboxStatus::Paused
            && sandbox.supports_retained_runtime_update()
            && !sandbox.requires_retained_runtime_transition()
            && sandbox.managed_desktop_runtime_confirmed()
            && sandbox
                .runtime_update_request()
                .is_none_or(|request| request.completed_at.is_some())
            && sandbox
                .retained_runtime_binding()
                .is_some_and(|runtime| runtime.runtime_version != image)
            && policy.enabled_at(at))
        .then(|| Self {
            image: image.into(),
            policy,
        })
    }

    pub fn admit_resume(
        &self,
        sandbox: &mut Sandbox,
        cause: SandboxReviveCause,
        at: String,
    ) -> Result<(), SandboxModelError> {
        sandbox.begin_revive_with_managed_runtime(cause, Some(&self.image), at)?;
        self.record_enablement(sandbox);
        Ok(())
    }

    pub fn admit_creation(
        &self,
        sandbox: &mut Sandbox,
        cause: SandboxReviveCause,
        at: String,
    ) -> Result<Option<SandboxEventKind>, SandboxModelError> {
        let event =
            sandbox.record_creation_admission_with_managed_runtime(cause, Some(&self.image), at)?;
        self.record_enablement(sandbox);
        Ok(event)
    }

    fn record_enablement(&self, sandbox: &mut Sandbox) {
        if let Some(request) = sandbox
            .lifecycle
            .runtime_update
            .as_mut()
            .and_then(|s| s.request.as_mut())
        {
            if request.automatic
                && request.completed_at.is_none()
                && request.target_version == self.image
            {
                self.policy.record_admission(request);
            }
        }
    }
}

impl Sandbox {
    pub fn newly_admitted_automatic_update<'a>(
        &self,
        next: &'a Self,
    ) -> Option<&'a super::SandboxRuntimeUpdateRequest> {
        let request = next.runtime_update_request()?;
        (request.automatic
            && request.completed_at.is_none()
            && self.runtime_update_request().is_none_or(|previous| {
                previous.requested_at != request.requested_at
                    || previous.target_version != request.target_version
                    || previous.started_at != request.started_at
            }))
        .then_some(request)
    }

    pub fn record_creation_with_runtime_selection(
        &mut self,
        target: Option<&AutomaticRuntimeUpdateTarget>,
        cause: SandboxReviveCause,
        at: String,
    ) -> Result<Option<SandboxEventKind>, SandboxModelError> {
        match target {
            Some(target) => target.admit_creation(self, cause, at),
            None => self.record_creation_admission(cause, at),
        }
    }
}

#[cfg(test)]
pub(super) fn fixture_policy(enabled_since: &str) -> AutomaticRuntimeUpdatePolicy {
    let mut settings = crate::PlatformSettings::default();
    settings.runtime_updates.auto_update_enabled = true;
    settings.runtime_updates.enabled_since = Some(enabled_since.into());
    settings.runtime_updates.enabled_revision = Some(1);
    AutomaticRuntimeUpdatePolicy::from_settings(&StoredPlatformSettings {
        settings,
        revision: 1,
        changes: Default::default(),
    })
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absent_policy_omits_the_setting_and_supplies_no_authority() {
        let settings = crate::PlatformSettings::default();
        let json = serde_json::to_value(&settings).unwrap();
        assert!(json.get("runtime_updates").is_none());
        assert_eq!(
            serde_json::from_value::<crate::PlatformSettings>(json).unwrap(),
            settings
        );
        let stored = StoredPlatformSettings {
            revision: 0,
            settings,
            changes: Default::default(),
        };
        assert_eq!(AutomaticRuntimeUpdatePolicy::from_settings(&stored), None);
    }

    #[test]
    fn enablement_requires_a_published_revision_and_a_valid_start() {
        let mut stored = StoredPlatformSettings {
            revision: 3,
            settings: crate::PlatformSettings::default(),
            changes: Default::default(),
        };
        let updates = &mut stored.settings.runtime_updates;
        updates.auto_update_enabled = true;
        updates.enabled_revision = Some(4);
        updates.enabled_since = Some("2026-01-02T00:00:00Z".into());
        assert_eq!(AutomaticRuntimeUpdatePolicy::from_settings(&stored), None);

        stored.revision = 4;
        let policy = AutomaticRuntimeUpdatePolicy::from_settings(&stored).unwrap();
        assert_eq!(policy.revision(), 4);
        assert_eq!(policy.enabled_revision(), 4);
        assert!(!policy.enabled_at("2026-01-01T23:59:59Z"));
        assert!(policy.enabled_at("2026-01-02T00:00:00Z"));

        stored.settings.runtime_updates.enabled_since = Some("invalid".into());
        assert_eq!(AutomaticRuntimeUpdatePolicy::from_settings(&stored), None);
    }

    #[test]
    fn runtime_update_reenablement_waits_for_a_fresh_daily_boundary() {
        let mut value = crate::sandbox::runtime_update_test_support::native();
        value
            .check_daily_runtime_update("image-v2", "2026-10-19T06:00:00Z")
            .unwrap();
        let mut settings = crate::PlatformSettings::default();
        settings.runtime_updates.auto_update_enabled = true;
        settings.runtime_updates.enabled_since = Some("2026-10-19T18:00:01Z".into());
        settings.runtime_updates.enabled_revision = Some(4);
        let policy = AutomaticRuntimeUpdatePolicy::from_settings(&crate::StoredPlatformSettings {
            revision: 4,
            settings,
            changes: Default::default(),
        })
        .unwrap();
        assert!(value
            .check_daily_runtime_update_since("image-v2", "2026-10-19T18:00:01Z", &policy)
            .unwrap());
        assert!(value.runtime_update_request().is_none());
        assert!(value
            .check_daily_runtime_update_since("image-v2", "2026-10-20T18:00:00Z", &policy)
            .unwrap());
        assert!(policy.covers(
            value.runtime_update_request().unwrap(),
            "2026-10-20T18:00:00Z",
        ));
    }
}
