//! Policy consumed by routed work before runtime adoption.

use super::retained_recovery::RetainedRecovery;
use crate::config::RoutingConfig;

pub(crate) struct StartupPolicy<'a> {
    routing: &'a RoutingConfig,
    replicated: bool,
}

impl<'a> StartupPolicy<'a> {
    pub(crate) fn new(routing: &'a RoutingConfig, replicated: bool) -> Self {
        Self {
            routing,
            replicated,
        }
    }

    pub(crate) fn external_outcome_observation(&self) -> bool {
        self.routing.external_outcome_observation_enabled
    }

    pub(crate) fn executor(&self) -> ExecutorPolicy {
        let legacy_pacing = self.routing.legacy_recovery_pacing_enabled && !self.replicated;
        ExecutorPolicy {
            preparation_acknowledgement: self.routing.preparation_acknowledgement_enabled,
            retained_recovery: legacy_pacing.then(RetainedRecovery::new),
        }
    }
}

#[derive(Default)]
pub(crate) struct ExecutorPolicy {
    preparation_acknowledgement: bool,
    retained_recovery: Option<RetainedRecovery>,
}

pub(super) struct WorkPolicy<'a> {
    pub(super) preparation_acknowledgement: bool,
    pub(super) recovery: Option<&'a RetainedRecovery>,
}

impl ExecutorPolicy {
    pub(super) fn for_work(&self) -> WorkPolicy<'_> {
        WorkPolicy {
            preparation_acknowledgement: self.preparation_acknowledgement,
            recovery: self.retained_recovery.as_ref(),
        }
    }

    #[cfg(test)]
    pub(super) fn enable_legacy_recovery_pacing(&mut self) {
        self.retained_recovery = Some(RetainedRecovery::new());
    }

    #[cfg(test)]
    pub(super) fn set_preparation_acknowledgement(&mut self, enabled: bool) {
        self.preparation_acknowledgement = enabled;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_policy_respects_disabled_settings() {
        let config = RoutingConfig::default();
        let startup = StartupPolicy::new(&config, false);
        assert!(!startup.external_outcome_observation());
        let executor = startup.executor();
        let work = executor.for_work();
        assert!(!work.preparation_acknowledgement);
        assert!(work.recovery.is_none());
    }

    #[test]
    fn legacy_pacing_only_applies_without_replication() {
        let config = RoutingConfig {
            external_outcome_observation_enabled: true,
            legacy_recovery_pacing_enabled: true,
            preparation_acknowledgement_enabled: true,
            ..Default::default()
        };
        for replicated in [false, true] {
            let startup = StartupPolicy::new(&config, replicated);
            assert!(startup.external_outcome_observation());
            let executor = startup.executor();
            let work = executor.for_work();
            assert!(work.preparation_acknowledgement);
            assert_eq!(work.recovery.is_some(), !replicated);
        }
    }

    #[test]
    fn work_reuses_the_same_recovery_state() {
        let config = RoutingConfig {
            legacy_recovery_pacing_enabled: true,
            ..Default::default()
        };
        let executor = StartupPolicy::new(&config, false).executor();
        let first = executor.for_work().recovery.unwrap();
        first.defer("first-target");
        let next = executor.for_work().recovery.unwrap();
        assert!(next.is_deferred("first-target"));
        assert!(!next.is_deferred("other-target"));
    }
}
