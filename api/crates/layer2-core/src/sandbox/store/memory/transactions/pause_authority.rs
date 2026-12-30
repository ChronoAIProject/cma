#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_authority_spec.rs");

/// The identity of one numbered Pause across lease renewal and takeover.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseLineage<'a> {
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub kind: u8,
    pub original_fence: u64,
    pub deadline_ms: i64,
}

/// The original physical target of a retained Pause.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseTarget<'a> {
    pub runtime: &'a str,
    pub boot: &'a str,
    pub generation: u64,
    pub home: &'a str,
}

/// Accept only the admitted operation lineage and original runtime target.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_authority_result(original, current, admitted_target, current_target, result)))]
pub fn matches_pause_authority(
    original: PauseLineage<'_>,
    current: PauseLineage<'_>,
    admitted_target: PauseTarget<'_>,
    current_target: PauseTarget<'_>,
) -> bool {
    original.sandbox == current.sandbox
        && original.operation == current.operation
        && original.kind == current.kind
        && original.original_fence == current.original_fence
        && original.deadline_ms == current.deadline_ms
        && admitted_target.runtime == current_target.runtime
        && admitted_target.boot == current_target.boot
        && admitted_target.generation == current_target.generation
        && admitted_target.home == current_target.home
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ExpiredPauseClaim {
    Live,
    Reacquire,
    TakeOver,
}

/// At expiry, renew custody for the incumbent or take it over for a different member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures expired_pause_claim_result(incumbent, receiver, expiry_ms, now_ms, result)))]
pub fn expired_pause_claim(
    incumbent: &str,
    receiver: &str,
    expiry_ms: i64,
    now_ms: i64,
) -> ExpiredPauseClaim {
    if now_ms < expiry_ms {
        ExpiredPauseClaim::Live
    } else if incumbent == receiver {
        ExpiredPauseClaim::Reacquire
    } else {
        ExpiredPauseClaim::TakeOver
    }
}

#[cfg(test)]
#[test]
fn pause_authority_requires_the_original_boot_and_fence() {
    let admitted = PauseLineage {
        sandbox: "sbx_a",
        operation: "pause",
        kind: 9,
        original_fence: 11,
        deadline_ms: 73,
    };
    let target = PauseTarget {
        runtime: "pod-a",
        boot: "boot-a",
        generation: 3,
        home: "home-a",
    };
    assert!(matches_pause_authority(admitted, admitted, target, target));
    let replacement = PauseTarget {
        boot: "boot-b",
        ..target
    };
    assert!(!matches_pause_authority(
        admitted,
        admitted,
        target,
        replacement
    ));
    let foreign = PauseLineage {
        original_fence: 12,
        ..admitted
    };
    assert!(!matches_pause_authority(admitted, foreign, target, target));
}

#[cfg(test)]
#[test]
fn expired_pause_claim_selects_exact_expiry_and_successor_member() {
    assert_eq!(
        expired_pause_claim("old", "new", 15, 14),
        ExpiredPauseClaim::Live
    );
    assert_eq!(
        expired_pause_claim("same", "same", 15, 15),
        ExpiredPauseClaim::Reacquire
    );
    assert_eq!(
        expired_pause_claim("old", "new", 15, 15),
        ExpiredPauseClaim::TakeOver
    );
}
