//! Decide which replacement receiver may take one reopened batch.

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
    pub same_sandbox: bool,
    pub owner_epoch: u64,
    pub generation: u64,
    pub newest_generation: u64,
    pub boot_is_exact: bool,
    pub payload_is_exact: bool,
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
        && facts.same_sandbox
        && facts.generation == facts.newest_generation
        && facts.owner_epoch != 0
        && facts.generation != 0
        && facts.boot_is_exact
        && facts.payload_is_exact
        && runtime_matches
        && !reuses_stopped_boot
        && home_matches
}

/// Rule — The operation, the Sandbox and the observed runtime must name the same Sandbox and generation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures revive_dispatch_request_rule(sandbox_operation, operation_names_sandbox, runtime_names_sandbox, generation, observed_generation, allowed)))]
pub fn revive_dispatch_request(
    sandbox_operation: bool,
    operation_names_sandbox: bool,
    runtime_names_sandbox: bool,
    generation: u64,
    observed_generation: u64,
) -> bool {
    sandbox_operation
        && operation_names_sandbox
        && runtime_names_sandbox
        && generation == observed_generation
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoredDispatch {
    Record,
    Recorded,
    Conflict,
}

/// Rule — One operation records one dispatch. The same dispatch may repeat and another one is a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(stored => ensures stored_dispatch_rule(existing_is_same, stored)))]
pub fn stored_dispatch(existing_is_same: Option<bool>) -> StoredDispatch {
    match existing_is_same {
        None => StoredDispatch::Record,
        Some(true) => StoredDispatch::Recorded,
        Some(false) => StoredDispatch::Conflict,
    }
}

/// Rule — Only a row that holds both a dispatch and its permit has a receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(pair => ensures dispatched_pair_rule(dispatch, permit, pair)))]
pub fn dispatched_pair<D, P>(dispatch: Option<D>, permit: Option<P>) -> Option<(D, P)> {
    match (dispatch, permit) {
        (Some(dispatch), Some(permit)) => Some((dispatch, permit)),
        _ => None,
    }
}

/// Rule — A retained dispatch is used only while it is authorized and its row still names the image of the retained runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(retained => ensures retained_dispatch_rule(*facts, stored_image, image, retained)))]
pub fn dispatch_is_retained(
    facts: &ReviveDispatchFacts<'_>,
    stored_image: Option<&str>,
    image: &str,
) -> bool {
    revive_dispatch_authorized(facts) && crate::rules::retained_text(stored_image, image).is_ok()
}
