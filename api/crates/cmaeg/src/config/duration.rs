//! Positive duration parsing shared by environment configuration.
use super::ConfigError;
use crate::effective_config::{self as capture};
use cma_effective_config::Setting;
use std::time::Duration;

pub(super) fn positive_duration(
    setting: &'static Setting<Duration>,
    default_ms: u64,
) -> Result<std::time::Duration, ConfigError> {
    let name = setting.descriptor().name();
    let input = capture::unicode(setting);
    let source = capture::origin(&input);
    let value = input.unwrap_or_else(|_| default_ms.to_string());
    let milliseconds = value
        .parse::<u64>()
        .ok()
        .filter(|value| {
            *value > 0
                && std::time::Instant::now()
                    .checked_add(std::time::Duration::from_millis(*value))
                    .is_some()
        })
        .ok_or_else(|| ConfigError::InvalidDuration {
            name,
            value: value.clone(),
        })?;
    Ok(capture::resolved(
        setting,
        Duration::from_millis(milliseconds),
        source,
    ))
}
