verus! {

pub open spec fn startup_schema_mode_rule(enabled: bool, mode: StartupSchemaMode) -> bool {
    (mode is Enforce) == enabled
}

pub open spec fn startup_schema_label_rule(mode: StartupSchemaMode, label: &str) -> bool {
    label@ == match mode {
        StartupSchemaMode::Observe => "observe"@,
        StartupSchemaMode::Enforce => "enforce"@,
    }
}
}
