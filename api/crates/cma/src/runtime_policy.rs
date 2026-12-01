use cma_runtime_policy::{RuntimePolicyReader, RuntimeSwitchKey, Scope, SnapshotCell, SourceMode};
use std::{sync::Arc, time::Instant};

pub(crate) fn source_mode(value: Option<&str>) -> Result<SourceMode, String> {
    match value {
        None | Some("environment") => Ok(SourceMode::Environment),
        Some("platform") => Ok(SourceMode::Platform),
        Some(_) => Err("CHRONO_RUNTIME_SWITCH_SOURCE must be environment or platform".into()),
    }
}

pub(crate) fn enabled(reader: &dyn RuntimePolicyReader, key: RuntimeSwitchKey) -> bool {
    reader.for_operation(Instant::now()).enabled(key) == Some(true)
}

impl crate::config::BackendFreeConfig {
    pub(crate) fn runtime_policy(&self) -> Arc<SnapshotCell> {
        match self.runtime_switch_source {
            SourceMode::Platform => Arc::new(SnapshotCell::platform(Scope::AgentManager)),
            SourceMode::Environment => {
                let mut values = cma_runtime_policy::RegistryV1::defaults(Scope::AgentManager);
                values.insert(RuntimeSwitchKey::SilentSignIn, self.silent_sign_in);
                Arc::new(
                    SnapshotCell::environment(Scope::AgentManager, values)
                        .expect("environment values cover the shared registry"),
                )
            }
        }
    }
}

impl crate::config::Config {
    pub(crate) fn runtime_policy(&self) -> Arc<SnapshotCell> {
        self.runtime_policy
            .get_or_init(|| Arc::new(self.new_runtime_policy()))
            .clone()
    }

    fn new_runtime_policy(&self) -> SnapshotCell {
        use RuntimeSwitchKey::*;
        if self.runtime_switch_source == SourceMode::Platform {
            return SnapshotCell::platform(Scope::AgentManager);
        }
        let features = &self.features;
        let mut values = cma_runtime_policy::RegistryV1::defaults(Scope::AgentManager);
        for (key, value) in [
            (
                ActivityReadSampling,
                self.activity_operational_read_sampling_enabled,
            ),
            (AgentFileReadTimings, features.agent_file_read_timings),
            (ManagerContextDiagnostics, features.context_diagnostics),
            (ObservationOpenTrace, self.observation_open_trace),
            (ReadFrameBudget, features.retain_read_frames),
            (SandboxAgentProjection, features.sandbox_agent_projection),
            (
                SandboxBindingHoldMetrics,
                features.sandbox_binding_hold_metrics,
            ),
            (
                SandboxDetailEnrichmentConcurrent,
                features.concurrent_sandbox_detail_enrichment,
            ),
            (SandboxDetailTimings, features.sandbox_detail_timings),
            (SilentSignIn, features.silent_sign_in),
        ] {
            values.insert(key, value);
        }
        SnapshotCell::environment(Scope::AgentManager, values)
            .expect("environment values cover the shared registry")
    }
}

mod refresh;
pub(crate) use refresh::Refresh;

#[cfg(test)]
pub(crate) fn install_test_policy(
    cell: &SnapshotCell,
    epoch: uuid::Uuid,
    revision: i64,
    switches: impl IntoIterator<Item = (RuntimeSwitchKey, bool)>,
) {
    use cma_runtime_policy::{RegistryV1, Revision, SnapshotVersion, ValidatedSnapshot};
    let mut values = RegistryV1::defaults(Scope::AgentManager);
    for (key, enabled) in switches {
        values.insert(key, enabled);
    }
    cell.install(
        ValidatedSnapshot::from_effective(
            SnapshotVersion::v1(epoch, Revision::new(revision).unwrap()),
            Scope::AgentManager,
            values,
        )
        .unwrap(),
        Instant::now(),
        std::time::Duration::ZERO,
    )
    .unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn environment_policy_captures_actual_configuration_without_expiry() {
        use cma_runtime_policy::RegistryV1;
        use RuntimeSwitchKey::*;
        let cases = [
            (
                ActivityReadSampling,
                "CHRONO_ACTIVITY_OPERATIONAL_READ_SAMPLING_ENABLED",
                false,
            ),
            (
                AgentFileReadTimings,
                "CHRONO_AGENT_FILE_READ_TIMINGS_ENABLED",
                false,
            ),
            (
                ManagerContextDiagnostics,
                "CHRONO_CMAEG_CONTEXT_DIAGNOSTICS_ENABLED",
                false,
            ),
            (
                ObservationOpenTrace,
                "CHRONO_OBSERVATION_OPEN_TRACE_ENABLED",
                false,
            ),
            (ReadFrameBudget, "CHRONO_READ_FRAME_BUDGET_ENABLED", false),
            (
                SandboxAgentProjection,
                "CHRONO_SANDBOX_AGENT_PROJECTION_ENABLED",
                false,
            ),
            (
                SandboxBindingHoldMetrics,
                "CHRONO_SANDBOX_BINDING_HOLD_METRICS_ENABLED",
                false,
            ),
            (
                SandboxDetailEnrichmentConcurrent,
                "CHRONO_SANDBOX_DETAIL_ENRICHMENT_CONCURRENT_ENABLED",
                false,
            ),
            (
                SandboxDetailTimings,
                "CHRONO_SANDBOX_DETAIL_TIMINGS_ENABLED",
                true,
            ),
            (SilentSignIn, "CHRONO_SILENT_SIGN_IN_ENABLED", false),
        ];
        assert_eq!(
            cases.map(|(key, _, _)| key),
            RegistryV1::keys(Scope::AgentManager)
                .filter(|key| key.spec().owner == Scope::AgentManager)
                .collect::<Vec<_>>()
                .as_slice()
        );
        for changed in
            std::iter::once(None).chain(cases.iter().flat_map(|&(key, name, _)| {
                [false, true].map(|enabled| Some((key, name, enabled)))
            }))
        {
            let overrides =
                changed.map(|(_, name, enabled)| (name, if enabled { "true" } else { "false" }));
            let config = crate::config::configured_fixture(overrides.as_slice()).unwrap();
            let cell = config.runtime_policy();
            assert!(Arc::ptr_eq(&cell, &config.clone().runtime_policy()));
            cell.mark_stale();
            let policy = cell.for_operation(Instant::now() + Duration::from_secs(120));
            assert_eq!(policy.source(), SourceMode::Environment);
            assert_eq!(
                policy.freshness(),
                cma_runtime_policy::Freshness::Environment
            );
            for (key, name, default) in cases {
                let expected = changed
                    .filter(|(changed, _, _)| *changed == key)
                    .map_or(default, |(_, _, enabled)| enabled);
                assert_eq!(policy.enabled(key), Some(expected), "{name}");
            }
            assert!(!config.runtime_switch_writes);
        }
    }

    #[test]
    fn explicit_platform_source_uses_cold_defaults_before_first_read() {
        use RuntimeSwitchKey::*;
        let config = crate::config::configured_fixture(&[
            ("CHRONO_RUNTIME_SWITCH_SOURCE", "platform"),
            ("CHRONO_SILENT_SIGN_IN_ENABLED", "true"),
        ])
        .unwrap();
        let policy = config.runtime_policy().for_operation(Instant::now());
        assert_eq!(policy.source(), SourceMode::Platform);
        assert_eq!(
            policy.freshness(),
            cma_runtime_policy::Freshness::ColdFallback
        );
        assert_eq!(policy.enabled(SilentSignIn), Some(false));
        assert_eq!(policy.enabled(SandboxDetailTimings), Some(true));
        assert!(!policy.allows_new_outbound());
        assert!(
            crate::config::configured_fixture(&[("CHRONO_RUNTIME_SWITCH_SOURCE", "unknown")])
                .is_err()
        );
    }
}
