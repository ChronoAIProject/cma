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
            // An unknown marker gets the same rollout defaults as production.
            Environment::Production | Environment::Unknown => Self::Production,
            Environment::Development => Self::Startup,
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
    fn qualified_rollout_defaults_follow_the_selected_profile() {
        for (marker, expected, source) in [
            (Some("staging"), true, DefaultSource::EnvironmentDefault),
            (Some("production"), false, DefaultSource::EnvironmentDefault),
            (Some("development"), false, DefaultSource::StartupDefault),
            (Some("STAGING"), false, DefaultSource::EnvironmentDefault),
            (None, false, DefaultSource::EnvironmentDefault),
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
    fn unknown_markers_use_production_rollout_defaults() {
        let production = DefaultProfile::from(EnvironmentContext::from_marker(Some("production")));
        for marker in [
            None,
            Some(""),
            Some("Staging"),
            Some(" staging"),
            Some("staging "),
            Some("staging\n"),
            Some("other"),
        ] {
            let context = EnvironmentContext::from_marker(marker);
            assert_eq!(context.environment(), Environment::Unknown);
            let profile = DefaultProfile::from(context);
            for startup_default in [true, false] {
                for explicit in [None, Some(false), Some(true)] {
                    for defaults in [DEFAULTS, None] {
                        assert_eq!(
                            profile.resolve(explicit, startup_default, defaults),
                            production.resolve(explicit, startup_default, defaults),
                            "marker={marker:?}, startup_default={startup_default}, explicit={explicit:?}, defaults={defaults:?}"
                        );
                    }
                }
            }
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
