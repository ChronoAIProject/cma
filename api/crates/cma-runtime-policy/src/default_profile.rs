use crate::{Environment, EnvironmentContext};

/// Defaults for a qualified rollout switch. Production rollout defaults are always off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvironmentDefaults {
    pub staging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultProfile {
    Startup,
    Staging,
    Production,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultSource {
    Explicit,
    StartupDefault,
    EnvironmentDefault,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DefaultDecision {
    pub enabled: bool,
    pub source: DefaultSource,
}

impl From<EnvironmentContext> for DefaultProfile {
    fn from(context: EnvironmentContext) -> Self {
        match context.environment() {
            Environment::Staging => Self::Staging,
            Environment::Production => Self::Production,
            Environment::Development | Environment::Unknown => Self::Startup,
        }
    }
}

impl DefaultProfile {
    /// The caller supplies environment defaults only after verifying the environment
    /// binding, adoption and qualification for the key.
    pub fn resolve(
        self,
        explicit: Option<bool>,
        startup_default: bool,
        qualified_defaults: Option<EnvironmentDefaults>,
    ) -> DefaultDecision {
        let environment_default = match (self, qualified_defaults) {
            (Self::Staging, Some(defaults)) => Some(defaults.staging),
            (Self::Production, Some(_)) => Some(false),
            _ => None,
        };
        let (enabled, source) = if let Some(explicit) = explicit {
            (explicit, DefaultSource::Explicit)
        } else if let Some(environment_default) = environment_default {
            (environment_default, DefaultSource::EnvironmentDefault)
        } else {
            (startup_default, DefaultSource::StartupDefault)
        };
        DefaultDecision { enabled, source }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULTS: Option<EnvironmentDefaults> = Some(EnvironmentDefaults { staging: true });

    #[test]
    fn only_qualified_staging_and_production_use_environment_defaults() {
        for (marker, expected, source) in [
            (Some("staging"), true, DefaultSource::EnvironmentDefault),
            (Some("production"), false, DefaultSource::EnvironmentDefault),
            (Some("development"), false, DefaultSource::StartupDefault),
            (Some("STAGING"), false, DefaultSource::StartupDefault),
            (None, false, DefaultSource::StartupDefault),
        ] {
            let profile = DefaultProfile::from(EnvironmentContext::from_marker(marker));
            assert_eq!(
                profile.resolve(None, false, DEFAULTS),
                DefaultDecision {
                    enabled: expected,
                    source,
                },
            );
            assert_eq!(
                profile.resolve(None, true, None),
                DefaultDecision {
                    enabled: true,
                    source: DefaultSource::StartupDefault,
                },
            );
        }
    }

    #[test]
    fn explicit_values_win_in_every_profile() {
        for profile in [
            DefaultProfile::Startup,
            DefaultProfile::Staging,
            DefaultProfile::Production,
        ] {
            for enabled in [false, true] {
                assert_eq!(
                    profile.resolve(Some(enabled), !enabled, DEFAULTS),
                    DefaultDecision {
                        enabled,
                        source: DefaultSource::Explicit,
                    },
                );
            }
        }
    }
}
