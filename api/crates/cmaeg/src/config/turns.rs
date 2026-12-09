use super::{positive_duration, ConfigError};
use crate::effective_config::{self as capture, registry};
use std::time::{Duration, Instant};
pub const CMAEG_TURN_TIMEOUT_MS: &str = "CMAEG_TURN_TIMEOUT_MS";
pub const CMAEG_DRAIN_SECONDS: &str = "CMAEG_DRAIN_SECONDS";
pub const CMAEG_BUSY_RETRY_MAX_MS: &str = "CMAEG_BUSY_RETRY_MAX_MS";
#[derive(Debug, Clone)]
pub struct TurnConfig {
    pub provider_execution_attribution_enabled: bool,
    pub turn_timeout: Duration,
    pub drain: Duration,
    pub busy_retry_max: Duration,
}
impl Default for TurnConfig {
    fn default() -> Self {
        Self {
            provider_execution_attribution_enabled: false,
            turn_timeout: Duration::from_secs(600),
            drain: Duration::from_secs(660),
            busy_retry_max: Duration::from_secs(180),
        }
    }
}
impl TurnConfig {
    pub(super) fn from_env() -> Result<Self, ConfigError> {
        let input = capture::unicode(&registry::CMAEG_DRAIN_SECONDS);
        let source = capture::origin(&input);
        let seconds = input
            .unwrap_or_else(|_| "660".into())
            .parse::<u64>()
            .ok()
            .filter(|value| {
                *value > 0
                    && Instant::now()
                        .checked_add(Duration::from_secs(*value))
                        .is_some()
            })
            .ok_or_else(|| ConfigError::InvalidManagement {
                detail: format!("{CMAEG_DRAIN_SECONDS} must be positive and representable"),
            })?;
        let drain = capture::resolved(
            &registry::CMAEG_DRAIN_SECONDS,
            Duration::from_secs(seconds),
            source,
        );
        Ok(Self {
            provider_execution_attribution_enabled: super::routing::write_flag(
                "CMAEG_PROVIDER_EXECUTION_ATTRIBUTION_ENABLED",
            )?,
            turn_timeout: positive_duration(
                &crate::effective_config::registry::CMAEG_TURN_TIMEOUT_MS,
                600000,
            )?,
            drain,
            busy_retry_max: positive_duration(
                &crate::effective_config::registry::CMAEG_BUSY_RETRY_MAX_MS,
                180000,
            )?,
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_turn_budgets_and_execution_attribution() {
        let config = super::TurnConfig::default();
        assert!(!config.provider_execution_attribution_enabled);
        assert_eq!(config.turn_timeout, std::time::Duration::from_secs(600));
    }
}
