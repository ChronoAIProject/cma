use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_command_origin_spec.rs");

/// The operation that parked this exact command, stable across custody changes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleCommandOrigin<'a> {
    pub sandbox: &'a str,
    pub operation: &'a str,
    pub fence: u64,
    pub kind: MajorOpKind,
}

/// Check the stored origin against a locked parent and its current or settled lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_command_origin_result(origin, sandbox, lease, result)))]
pub fn lifecycle_command_origin_matches(
    origin: LifecycleCommandOrigin<'_>,
    sandbox: &str,
    lease: &ActiveOpLease,
) -> bool {
    let observed = lease.observe();
    origin.sandbox == sandbox
        && origin.operation == observed.id
        && origin.fence == observed.origin
        && origin.kind as u8 == observed.kind as u8
}

/// Bind a command from the settled Pause to the freshly admitted Revive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_pause_command_result(origin, sandbox, pause, revive, result)))]
pub fn transfer_pause_command<'a>(
    origin: LifecycleCommandOrigin<'_>,
    sandbox: &'a str,
    pause: &ActiveOpLease,
    revive: &'a ActiveOpLease,
) -> Option<LifecycleCommandOrigin<'a>> {
    let original = pause.observe();
    let admitted = revive.observe();
    if matches!(original.kind, MajorOpKind::PauseSandbox)
        && matches!(original.phase, OpExecPhase::Executing)
        && matches!(admitted.kind, MajorOpKind::ReviveSandbox)
        && matches!(admitted.phase, OpExecPhase::Executing)
        && admitted.id != original.id
        && admitted.fence > original.fence
        && admitted.fence == admitted.origin
        && lifecycle_command_origin_matches(origin, sandbox, pause)
    {
        Some(LifecycleCommandOrigin {
            sandbox,
            operation: admitted.id,
            fence: admitted.origin,
            kind: admitted.kind,
        })
    } else {
        None
    }
}

/// The custody coordinates stored on either the command or its ordered lane.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TriggerLease<'a> {
    pub agent: &'a str,
    pub command: &'a str,
    pub holder: &'a str,
    pub fence: u64,
    pub until: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TriggerCommand<'a> {
    pub id: &'a str,
    pub order: u64,
    pub revision: u64,
    pub lease: Option<TriggerLease<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct TriggerLane<'a> {
    pub last_order: u64,
    pub lease: Option<TriggerLease<'a>>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TriggerParking {
    Conflict,
    RevisionOverflow,
    Park { revision: u64, clear_lane: bool },
}

/// Advance the authorized command and release the lane only for the same stored claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures trigger_parking_result(command, lane, result)))]
pub fn trigger_parking(
    command: TriggerCommand<'_>,
    lane: Option<TriggerLane<'_>>,
) -> TriggerParking {
    if command.revision >= i64::MAX as u64 {
        return TriggerParking::RevisionOverflow;
    }
    let Some(lane) = lane else {
        return TriggerParking::Conflict;
    };
    if lane.last_order < command.order {
        return TriggerParking::Conflict;
    }
    let clear_lane = match lane.lease {
        Some(held) if held.command == command.id => {
            let Some(stored) = command.lease else {
                return TriggerParking::Conflict;
            };
            if held.agent != stored.agent
                || held.command != stored.command
                || held.holder != stored.holder
                || held.fence != stored.fence
                || held.until != stored.until
            {
                return TriggerParking::Conflict;
            }
            true
        }
        _ => false,
    };
    TriggerParking::Park {
        revision: command.revision + 1,
        clear_lane,
    }
}

#[cfg(test)]
#[test]
fn trigger_parking_distinguishes_other_and_mismatched_lane_custody() {
    let held = TriggerLease {
        agent: "agent",
        command: "trigger",
        holder: "worker",
        fence: 11,
        until: "expiry",
    };
    let plan = |revision, last_order, lane| {
        trigger_parking(
            TriggerCommand {
                id: "trigger",
                order: 4,
                revision,
                lease: Some(held),
            },
            Some(TriggerLane {
                last_order,
                lease: lane,
            }),
        )
    };
    assert_eq!(
        plan(7, 4, Some(held)),
        TriggerParking::Park {
            revision: 8,
            clear_lane: true,
        }
    );
    assert_eq!(
        plan(
            7,
            4,
            Some(TriggerLease {
                command: "other",
                ..held
            })
        ),
        TriggerParking::Park {
            revision: 8,
            clear_lane: false,
        }
    );
    assert_eq!(
        plan(
            7,
            4,
            Some(TriggerLease {
                until: "later",
                ..held
            })
        ),
        TriggerParking::Conflict
    );
    assert_eq!(plan(7, 3, Some(held)), TriggerParking::Conflict);
    assert_eq!(
        plan(i64::MAX as u64, 4, Some(held)),
        TriggerParking::RevisionOverflow
    );
}

#[cfg(test)]
#[test]
fn a_pause_message_keeps_its_origin_through_takeover() {
    let pause = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "original".into(),
        1_000,
    )
    .unwrap();
    let settled = pause
        .take_over("successor".into(), pause.lease_until_ms)
        .unwrap();
    let revive = ActiveOpLease::successor(
        Some(&settled),
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "successor".into(),
        settled.lease_until_ms,
    )
    .unwrap();
    let origin = LifecycleCommandOrigin {
        sandbox: "sandbox",
        operation: &pause.op_id,
        fence: pause.op_fence,
        kind: MajorOpKind::PauseSandbox,
    };
    assert!(lifecycle_command_origin_matches(
        origin, "sandbox", &settled
    ));
    assert!(!lifecycle_command_origin_matches(origin, "other", &settled));
    let transferred = transfer_pause_command(origin, "sandbox", &settled, &revive).unwrap();
    assert_eq!(transferred.operation, revive.op_id);
    assert_eq!(transferred.fence, revive.op_fence);
    assert!(matches!(transferred.kind, MajorOpKind::ReviveSandbox));
    assert!(transfer_pause_command(origin, "other", &settled, &revive).is_none());
    assert!(transfer_pause_command(
        LifecycleCommandOrigin {
            fence: settled.op_fence,
            ..origin
        },
        "sandbox",
        &settled,
        &revive
    )
    .is_none());
}
