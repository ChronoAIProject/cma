//! Maintenance commands retain their original reads and do not emit a serve snapshot.

use cma_effective_config::{Mode, ProcessEnv, Protected, ReadPhase, Recorder, Scope, Setting};
use std::env::VarError;

use super::{flags, protected, registry, Input};

pub(crate) use super::CHRONO_SANDBOX_PROVIDER as SANDBOX_PROVIDER;
pub(crate) use flags::CHRONO_AGENT_MANAGER_REPLICAS_ENABLED;
pub(crate) use protected::{
    CHRONO_AUTH_ENCRYPTION_KEY, CHRONO_MONGODB_AUTHORITY_MODE, CHRONO_MONGODB_DATABASE,
    CHRONO_MONGODB_URI, CHRONO_USAGE_METRICS_URL,
};

cma_effective_config::settings! {
    DESCRIPTORS {
        pub(crate) CHRONO_MEASURED_BATCH_ENABLED: bool = Setting::boolean("CHRONO_MEASURED_BATCH_ENABLED", Scope::OperatorCommand, ReadPhase::OperatorCommand);
        pub(crate) CHRONO_MEASURED_CAPTURE_ENABLED: bool = Setting::boolean("CHRONO_MEASURED_CAPTURE_ENABLED", Scope::OperatorCommand, ReadPhase::OperatorCommand);
        pub(crate) CHRONO_MEASURED_INDEX_WRITER_FLOOR_SHA256: Protected = Setting::protected("CHRONO_MEASURED_INDEX_WRITER_FLOOR_SHA256", Scope::OperatorCommand, ReadPhase::OperatorCommand);
        pub(crate) CHRONO_HOME_BACKUP_EXPORT_SOURCE_SHA: Protected = Setting::protected("CHRONO_HOME_BACKUP_EXPORT_SOURCE_SHA", Scope::OperatorCommand, ReadPhase::OperatorCommand);
    }
}

pub(crate) fn read<T>(setting: &'static Setting<T>) -> Result<String, VarError> {
    let mut recorder = Recorder::new(registry(), Mode::OperatorCommand);
    ProcessEnv::unicode().read(setting, &mut recorder)
}

/// Preserve the injected lookup shape for commands that reuse a complete
/// configuration parser. All process reads still require a declared handle.
pub(crate) fn read_for_parser(name: &str) -> Result<String, VarError> {
    match Input::lookup(name).ok_or(VarError::NotPresent)? {
        Input::Bool(setting) => read(setting),
        Input::Protected(setting) => read(setting),
        Input::Bundle(setting) => read(setting),
        Input::Unsigned(setting) => read(setting),
        Input::OptionalUnsigned(setting) => read(setting),
        Input::Duration(setting) => read(setting),
        Input::OptionalDuration(setting) => read(setting),
        Input::Labels(setting) => read(setting),
    }
}

pub(crate) fn mongo_authority(
) -> Result<cma_service_auth::mongodb_authority::MongoAuthorityMode, &'static str> {
    use cma_service_auth::mongodb_authority::MongoAuthorityMode;
    match read(&CHRONO_MONGODB_AUTHORITY_MODE) {
        Ok(value) => MongoAuthorityMode::parse(Some(&value)),
        Err(VarError::NotPresent) => MongoAuthorityMode::parse(None),
        Err(VarError::NotUnicode(_)) => Err("MongoDB authority mode must be valid UTF-8"),
    }
}
