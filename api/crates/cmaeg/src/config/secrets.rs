use super::ConfigError;
use crate::effective_config::{conditional, masked, native};
use cma_effective_config::{Origin, Protected, Setting};
use std::fs;

/// Accept Kubernetes Secret environment injection, retaining optional file
/// configuration for existing operators. Refuse ambiguous sources at startup.
pub(crate) fn read(
    setting: &'static Setting<Protected>,
    file_setting: &'static Setting<Protected>,
) -> Result<String, ConfigError> {
    let name = setting.descriptor().name();
    let file_name = file_setting.descriptor().name();
    let direct = native(setting);
    let file = native(file_setting);
    let via_file = file.is_some();
    let content = match (direct, file) {
        (Some(_), Some(_)) => {
            return Err(ConfigError::InvalidManagement {
                detail: format!("set only one of {name} and {file_name}"),
            });
        }
        (Some(value), None) => value
            .into_string()
            .map_err(|_| ConfigError::InvalidManagement {
                detail: format!("{name} must contain UTF-8 text"),
            })?,
        (None, Some(path)) => {
            fs::read_to_string(path).map_err(|_| ConfigError::InvalidManagement {
                detail: format!("cannot read {file_name}"),
            })?
        }
        (None, None) => {
            return Err(ConfigError::InvalidManagement {
                detail: format!("{name} or {file_name} must be set"),
            });
        }
    };
    let value = content.trim().to_owned();
    if value.is_empty() || value.lines().count() != 1 {
        return Err(ConfigError::InvalidManagement {
            detail: format!("{name} must contain one non-empty line"),
        });
    }
    if via_file {
        masked(setting, Origin::SecretFile);
        masked(file_setting, Origin::SecretFile);
    } else {
        masked(setting, Origin::Env);
        conditional(file_setting);
    }
    Ok(value)
}
