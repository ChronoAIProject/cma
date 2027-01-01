#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("cli_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AuditCliLimits {
    pub deadline_seconds: u64,
    pub server_selection_seconds: u64,
    pub connect_seconds: u64,
}

// Rule — The private command retains its full timeout and both driver timeouts.
#[cfg_attr(verus_keep_ghost, verus_spec(limits => ensures audit_cli_limits_rule(limits)))]
pub fn audit_cli_limits() -> AuditCliLimits {
    AuditCliLimits {
        deadline_seconds: 20,
        server_selection_seconds: 3,
        connect_seconds: 3,
    }
}

// Rule — Keep a successful codec result and give each failed phase its exact public error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures audit_cli_codec_rule(phase, value, result)))]
pub fn audit_cli_codec<T>(phase: CliCodec, value: Option<T>) -> Result<T, &'static str> {
    match (phase, value) {
        (_, Some(value)) => Ok(value),
        (CliCodec::Request, None) => Err("invalid_selection"),
        (CliCodec::Report, None) => Err("invalid_snapshot"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CliCodec {
    Request,
    Report,
}
