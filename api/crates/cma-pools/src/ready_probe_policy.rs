//! Which prepared Ready failures may retry in their observed stage.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ready_probe_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyProbeStage {
    Runtime,
    Session,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyProbeErrorKind {
    Unavailable,
    ClaimWaiting,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(retry => ensures ready_probe_retry_rule(stage, error, retry)))]
pub fn should_retry_ready_probe(stage: ReadyProbeStage, error: ReadyProbeErrorKind) -> bool {
    match error {
        ReadyProbeErrorKind::Unavailable => true,
        ReadyProbeErrorKind::ClaimWaiting => matches!(stage, ReadyProbeStage::Runtime),
        ReadyProbeErrorKind::Refused => false,
    }
}
