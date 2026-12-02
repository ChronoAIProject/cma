//! Describe inputs scoped to maintenance commands.

use cma_effective_config::{Protected, ReadPhase, Scope, Setting};

cma_effective_config::settings! {
    DESCRIPTORS {
        pub(crate) CHRONO_MEASURED_BATCH_ENABLED: bool = Setting::boolean("CHRONO_MEASURED_BATCH_ENABLED", Scope::OperatorCommand, ReadPhase::OperatorCommand);
        pub(crate) CHRONO_MEASURED_CAPTURE_ENABLED: bool = Setting::boolean("CHRONO_MEASURED_CAPTURE_ENABLED", Scope::OperatorCommand, ReadPhase::OperatorCommand);
        pub(crate) CHRONO_MEASURED_INDEX_WRITER_FLOOR_SHA256: Protected = Setting::protected("CHRONO_MEASURED_INDEX_WRITER_FLOOR_SHA256", Scope::OperatorCommand, ReadPhase::OperatorCommand);
        pub(crate) CHRONO_HOME_BACKUP_EXPORT_SOURCE_SHA: Protected = Setting::protected("CHRONO_HOME_BACKUP_EXPORT_SOURCE_SHA", Scope::OperatorCommand, ReadPhase::OperatorCommand);
    }
}
