//! Decide which replacement receiver may take one reopened batch.

use crate::rules::{lower_hex_64, retained_text};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("revive_dispatch_rules_spec.rs");

/// Rule — A runtime boot is exactly 32 lowercase hexadecimal digits.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures lower_hex_32_rule(bytes@, valid)))]
pub fn lower_hex_32(bytes: &[u8]) -> bool {
    if bytes.len() != 32 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= bytes.len(), bytes.len() == 32,
            forall |i: int| 0 <= i < index ==> lower_hex_byte(#[trigger] bytes@[i]),
        decreases bytes.len() - index
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f') {
            return false;
        }
        index += 1;
    }
    true
}

/// The retained Revive, its new receiver and the batch that it would send.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct ReviveDispatchFacts<'a> {
    pub kind: MajorOpKind,
    pub phase: OpExecPhase,
    pub status: SandboxStatus,
    pub sandbox: &'a str,
    pub requested_sandbox: &'a str,
    pub owner_epoch: u64,
    pub generation: u64,
    pub newest_generation: u64,
    pub payload: &'a str,
    pub runtime: &'a str,
    pub retained_runtime: Option<&'a str>,
    pub boot: &'a str,
    pub stopped_boot: Option<&'a str>,
    pub home: &'a str,
    pub retained_home: Option<&'a str>,
}

/// Rule — An executing Revive sends its batch only to a new boot of the retained runtime and home, at its newest generation and under a claimed epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(authorized => ensures revive_dispatch_authorized_rule(*facts, authorized)))]
pub fn revive_dispatch_authorized(facts: &ReviveDispatchFacts<'_>) -> bool {
    let runtime_matches = match facts.retained_runtime {
        Some(runtime) => runtime == facts.runtime,
        None => false,
    };
    let reuses_stopped_boot = match facts.stopped_boot {
        Some(boot) => boot == facts.boot,
        None => false,
    };
    let home_matches = match facts.retained_home {
        Some(home) => home == facts.home,
        None => false,
    };
    matches!(facts.kind, MajorOpKind::ReviveSandbox)
        && matches!(facts.phase, OpExecPhase::Executing)
        && matches!(facts.status, SandboxStatus::Reviving)
        && facts.sandbox == facts.requested_sandbox
        && facts.generation == facts.newest_generation
        && facts.owner_epoch != 0
        && facts.generation != 0
        && lower_hex_32(facts.boot.as_bytes())
        && lower_hex_64(facts.payload.as_bytes())
        && runtime_matches
        && !reuses_stopped_boot
        && home_matches
}

// Rule — A recorded dispatch also needs the original image in the same row.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures revive_dispatch_readback_rule(*facts, stored_image, retained_image, accepted)
))]
pub fn revive_dispatch_readback(
    facts: &ReviveDispatchFacts<'_>,
    stored_image: Option<&str>,
    retained_image: &str,
) -> bool {
    revive_dispatch_authorized(facts) && retained_text(stored_image, retained_image).is_ok()
}
