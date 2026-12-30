use cma_operation_runner::receiver::{
    receiver_claim_context_matches, ReceiverClaim, ReceiverQuiescence,
};
use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_authority_spec.rs");

/// The identity of one numbered Pause across lease renewal and takeover.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PauseLineage<'a> {
    pub sandbox: &'a str,
    pub lease: &'a ActiveOpLease,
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
    let admitted = original.lease.observe();
    let observed = current.lease.observe();
    original.sandbox == current.sandbox
        && admitted.id == observed.id
        && admitted.kind as u8 == observed.kind as u8
        && admitted.origin == observed.origin
        && admitted.deadline_ms == observed.deadline_ms
        && admitted_target.runtime == current_target.runtime
        && admitted_target.boot == current_target.boot
        && admitted_target.generation == current_target.generation
        && admitted_target.home == current_target.home
}

/// Stored runtime fields for the locked Pause authority lookup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PauseRuntimeObservation<'a> {
    pub runtime: &'a str,
    pub boot: Option<&'a str>,
    pub generation: Option<u64>,
}

/// Borrow a retained target only from complete runtime and Home observations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_pause_target_result(runtime, home, result)))]
pub fn retained_pause_target<'a>(
    runtime: Option<PauseRuntimeObservation<'a>>,
    home: Option<&'a str>,
) -> Option<PauseTarget<'a>> {
    let runtime = runtime?;
    Some(PauseTarget {
        runtime: runtime.runtime,
        boot: runtime.boot?,
        generation: runtime.generation?,
        home: home?,
    })
}

/// Return the exact stored lease when it still belongs to the admitted runtime and operation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_pause_lease_result(admitted, sandbox, lease, runtime, home, result)))]
pub fn observed_pause_lease<'a>(
    admitted: ReceiverClaim<'_>,
    sandbox: &str,
    lease: Option<&'a ActiveOpLease>,
    runtime: Option<PauseRuntimeObservation<'_>>,
    home: Option<&str>,
) -> Option<&'a ActiveOpLease> {
    let stored = lease?;
    let runtime = runtime?;
    let home = home?;
    let ReceiverQuiescence::RetainedRuntime(target) = admitted.target else {
        return None;
    };
    let current_target = PauseTarget {
        runtime: runtime.runtime,
        boot: runtime.boot?,
        generation: runtime.generation?,
        home,
    };
    let admitted_target = PauseTarget {
        runtime: target.runtime,
        boot: target.boot,
        generation: admitted.generation,
        home: target.home,
    };
    if matches_pause_authority(
        PauseLineage {
            sandbox: admitted.sandbox,
            lease: admitted.lease,
        },
        PauseLineage {
            sandbox,
            lease: stored,
        },
        admitted_target,
        current_target,
    ) {
        Some(stored)
    } else {
        None
    }
}

/// Admit only the requested context for the actual current memory Pause lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_marker_claim_result(admitted, stored, requested, result)))]
pub fn matches_pause_marker_claim(
    admitted: ReceiverClaim<'_>,
    stored: &ActiveOpLease,
    requested: ReceiverClaim<'_>,
) -> bool {
    receiver_claim_context_matches(admitted, requested)
        && admitted.epoch == requested.epoch
        && (stored.renews(requested.lease) || stored.confirms_rollback_of(requested.lease))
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseLeaseAdvance {
    StillLive,
    CannotAdvance,
    Install(ActiveOpLease),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseLeaseLookup<'a> {
    Missing,
    StaleFence,
    Current(&'a ActiveOpLease),
}

/// Only a Pausing Sandbox with a numbered Pause lease may request expiry acquisition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_claim_eligible(status, stored, result)))]
pub fn pause_claim_lease(
    status: SandboxStatus,
    stored: Option<&ActiveOpLease>,
) -> Option<&ActiveOpLease> {
    let lease = stored?;
    if matches!(status, SandboxStatus::Pausing)
        && matches!(lease.observe().kind, MajorOpKind::PauseSandbox)
    {
        Some(lease)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PauseAdmissionLease<'a> {
    Unchanged,
    Missing,
    Park(&'a ActiveOpLease),
}

/// Select the staged Pause lease only for a fresh transition into Pausing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_admission_lease_result(previous, staged, lease, result)))]
pub fn pause_admission_lease(
    previous: SandboxStatus,
    staged: SandboxStatus,
    lease: Option<&ActiveOpLease>,
) -> PauseAdmissionLease<'_> {
    if !matches!(previous, SandboxStatus::Active) || !matches!(staged, SandboxStatus::Pausing) {
        return PauseAdmissionLease::Unchanged;
    }
    match pause_claim_lease(staged, lease) {
        Some(lease) => PauseAdmissionLease::Park(lease),
        None => PauseAdmissionLease::Missing,
    }
}

/// Match the expected write fence against the actual stored lease before testing the whole row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_lease_lookup_result(expected, stored, result)))]
pub fn lookup_pause_lease<'a>(
    expected: &ActiveOpLease,
    stored: Option<&'a ActiveOpLease>,
) -> PauseLeaseLookup<'a> {
    let Some(incumbent) = stored else {
        return PauseLeaseLookup::Missing;
    };
    if incumbent.observe().fence != expected.observe().fence {
        return PauseLeaseLookup::StaleFence;
    }
    PauseLeaseLookup::Current(incumbent)
}

/// Advance the actual lease only at or after expiry and retain its operation lineage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_lease_advance_result(incumbent, member@, now_ms, result)))]
pub fn advance_expired_pause_lease(
    incumbent: &ActiveOpLease,
    member: String,
    now_ms: i64,
) -> PauseLeaseAdvance {
    let lease = incumbent.observe();
    let successor = match expired_pause_claim(lease.owner, member.as_str(), lease.until_ms, now_ms)
    {
        ExpiredPauseClaim::Live => return PauseLeaseAdvance::StillLive,
        ExpiredPauseClaim::Reacquire => incumbent.reacquire_expired(now_ms),
        ExpiredPauseClaim::TakeOver => incumbent.take_over(member, now_ms),
    };
    match successor {
        Some(lease) => PauseLeaseAdvance::Install(lease),
        None => PauseLeaseAdvance::CannotAdvance,
    }
}

/// Install all eight stored fields and return the admitted successor.
#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures numbered_claim_install_result(&successor, *final(slot), &applied)))]
pub fn install_numbered_claim_lease(
    slot: &mut Option<ActiveOpLease>,
    successor: ActiveOpLease,
) -> ActiveOpLease {
    *slot = Some(successor.copy_exact());
    successor
}

#[cfg(test)]
#[test]
fn numbered_claim_installs_and_returns_the_same_successor() {
    use cma_sandbox_domain::lease::OpExecPhase;

    for kind in [MajorOpKind::PauseSandbox, MajorOpKind::ReviveSandbox] {
        let incumbent =
            ActiveOpLease::successor(None, "operation".into(), kind, "old".into(), 1_000).unwrap();
        let mut successor = incumbent.take_over("next".into(), 6_000).unwrap();
        successor.phase = OpExecPhase::FencingRollback;
        let expected = successor.clone();
        let mut slot = Some(incumbent);
        let returned = install_numbered_claim_lease(&mut slot, successor);
        assert_eq!(slot, Some(expected.clone()));
        assert_eq!(returned, expected);
        assert_eq!(returned.op_fence, 2);
        assert_eq!(returned.originating_fence(), 1);
    }
}

#[cfg(test)]
#[test]
fn pause_authority_requires_the_original_boot_and_fence() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let original = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1_000,
    )
    .unwrap();
    let admitted = PauseLineage {
        sandbox: "sbx_a",
        lease: &original,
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
    let mut unrelated = original.clone();
    unrelated.op_fence = 2;
    let foreign = PauseLineage {
        lease: &unrelated,
        ..admitted
    };
    assert!(!matches_pause_authority(admitted, foreign, target, target));

    let mut successor = original.take_over("receiver".into(), 6_000).unwrap();
    let resumed = PauseLineage {
        lease: &successor,
        ..admitted
    };
    assert!(matches_pause_authority(admitted, resumed, target, target));
    successor.deadline_at_ms += 1;
    let changed_deadline = PauseLineage {
        lease: &successor,
        ..admitted
    };
    assert!(!matches_pause_authority(
        admitted,
        changed_deadline,
        target,
        target
    ));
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

#[cfg(test)]
#[test]
fn pause_lease_advance_keeps_origin_deadline_and_phase() {
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
    let mut incumbent = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1_000,
    )
    .unwrap();
    incumbent.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        advance_expired_pause_lease(&incumbent, "successor".into(), 5_999),
        PauseLeaseAdvance::StillLive
    );
    for member in ["owner", "successor"] {
        let PauseLeaseAdvance::Install(lease) =
            advance_expired_pause_lease(&incumbent, member.into(), 31_001)
        else {
            panic!("the expired write lease can advance after the effect deadline");
        };
        assert_eq!(lease.op_id, "pause");
        assert_eq!(lease.owner_member, member);
        assert_eq!(lease.op_fence, 2);
        assert_eq!(lease.originating_fence(), 1);
        assert_eq!(lease.deadline_at_ms, 31_000);
        assert_eq!(lease.lease_until_ms, 36_001);
        assert_eq!(lease.phase, OpExecPhase::FencingRollback);
    }
    incumbent.op_fence = i64::MAX as u64;
    assert_eq!(
        advance_expired_pause_lease(&incumbent, "successor".into(), 31_001),
        PauseLeaseAdvance::CannotAdvance
    );
}

#[cfg(test)]
#[test]
fn pause_lease_lookup_distinguishes_missing_stale_and_current_fences() {
    use cma_sandbox_domain::lease::MajorOpKind;
    let expected = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1_000,
    )
    .unwrap();
    let mut stored = expected.clone();
    stored.op_fence = 2;
    assert_eq!(
        lookup_pause_lease(&expected, None),
        PauseLeaseLookup::Missing
    );
    assert_eq!(
        lookup_pause_lease(&expected, Some(&stored)),
        PauseLeaseLookup::StaleFence
    );
    assert_eq!(
        lookup_pause_lease(&stored, Some(&expected)),
        PauseLeaseLookup::StaleFence
    );
    stored.op_fence = 1;
    stored.lease_until_ms = 6_001;
    assert!(
        matches!(lookup_pause_lease(&expected, Some(&stored)), PauseLeaseLookup::Current(lease) if std::ptr::eq(lease, &stored))
    );
}

#[cfg(test)]
#[test]
fn pause_marker_claim_checks_the_current_lease_and_complete_context() {
    use cma_operation_runner::receiver::{ReceiverIdentity, ReceiverQuiescence, ReceiverResource};
    use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

    let admitted = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let context = ReceiverClaim {
        sandbox: "sbx_a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-a",
            boot: "boot-a",
            home: "home-a",
        }),
        lease: &admitted,
        epoch: 0,
        generation: 3,
        attempt: 0,
    };
    assert!(matches_pause_marker_claim(context, &admitted, context));

    let mut marked = admitted.clone();
    marked.phase = OpExecPhase::FencingRollback;
    assert!(matches_pause_marker_claim(context, &marked, context));
    let requested = ReceiverClaim {
        lease: &marked,
        ..context
    };
    assert!(!matches_pause_marker_claim(context, &admitted, requested));
    assert!(!matches_pause_marker_claim(
        context,
        &marked,
        ReceiverClaim {
            epoch: 1,
            ..requested
        },
    ));
    assert!(!matches_pause_marker_claim(
        context,
        &marked,
        ReceiverClaim {
            resource: ReceiverResource::Agent("agt_a"),
            ..requested
        },
    ));
    let successor = marked.take_over("receiver".into(), 6_000).unwrap();
    assert!(!matches_pause_marker_claim(context, &successor, requested));
    assert!(matches_pause_marker_claim(
        context,
        &successor,
        ReceiverClaim {
            lease: &successor,
            ..context
        },
    ));
}

#[cfg(test)]
#[test]
fn pause_claim_lease_accepts_only_an_in_flight_pause() {
    let pause = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "owner".into(),
        1_000,
    )
    .unwrap();
    let revive = ActiveOpLease::successor(
        None,
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "owner".into(),
        1_000,
    )
    .unwrap();
    assert!(pause_claim_lease(SandboxStatus::Pausing, None).is_none());
    assert!(pause_claim_lease(SandboxStatus::Pausing, Some(&revive)).is_none());
    assert!(pause_claim_lease(SandboxStatus::Paused, Some(&pause)).is_none());
    assert!(std::ptr::eq(
        pause_claim_lease(SandboxStatus::Pausing, Some(&pause)).unwrap(),
        &pause
    ));
}

#[cfg(test)]
#[test]
fn observed_pause_lease_needs_the_complete_pinned_target() {
    use cma_operation_runner::receiver::{ReceiverIdentity, ReceiverResource};

    let lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let admitted = ReceiverClaim {
        sandbox: "sbx_a",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime-a",
            boot: "boot-a",
            home: "home-a",
        }),
        lease: &lease,
        epoch: 0,
        generation: 3,
        attempt: 0,
    };
    let successor = lease.take_over("receiver".into(), 6_000).unwrap();
    let runtime = |boot, generation| {
        Some(PauseRuntimeObservation {
            runtime: "runtime-a",
            boot,
            generation,
        })
    };

    let exact = observed_pause_lease(
        admitted,
        "sbx_a",
        Some(&successor),
        runtime(Some("boot-a"), Some(3)),
        Some("home-a"),
    );
    assert!(std::ptr::eq(exact.unwrap(), &successor));
    for (current, home) in [
        (None, Some("home-a")),
        (runtime(None, Some(3)), Some("home-a")),
        (runtime(Some("boot-a"), None), Some("home-a")),
        (runtime(Some("boot-a"), Some(4)), Some("home-a")),
        (runtime(Some("boot-a"), Some(3)), None),
        (runtime(Some("boot-a"), Some(3)), Some("home-b")),
    ] {
        assert!(observed_pause_lease(admitted, "sbx_a", Some(&successor), current, home).is_none());
    }

    let allocation = ReceiverClaim {
        target: ReceiverQuiescence::Allocation {
            id: "allocation",
            claim: None,
            controller: None,
        },
        ..admitted
    };
    assert!(observed_pause_lease(
        allocation,
        "sbx_a",
        Some(&successor),
        runtime(Some("boot-a"), Some(3)),
        Some("home-a"),
    )
    .is_none());
}

#[cfg(test)]
#[test]
fn pause_admission_only_parks_agents_on_a_fresh_pause_transition() {
    let lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();

    assert!(matches!(
        pause_admission_lease(SandboxStatus::Pausing, SandboxStatus::Pausing, Some(&lease)),
        PauseAdmissionLease::Unchanged
    ));
    assert!(matches!(
        pause_admission_lease(SandboxStatus::Active, SandboxStatus::Paused, Some(&lease)),
        PauseAdmissionLease::Unchanged
    ));
    assert!(matches!(
        pause_admission_lease(SandboxStatus::Active, SandboxStatus::Pausing, None),
        PauseAdmissionLease::Missing
    ));
    assert!(matches!(
        pause_admission_lease(SandboxStatus::Active, SandboxStatus::Pausing, Some(&lease)),
        PauseAdmissionLease::Park(found) if std::ptr::eq(found, &lease)
    ));
}

#[cfg(test)]
#[test]
fn retained_pause_target_preserves_fields_and_requires_all_of_them() {
    let observation = |boot, generation| {
        Some(PauseRuntimeObservation {
            runtime: "runtime-a",
            boot,
            generation,
        })
    };
    let target =
        retained_pause_target(observation(Some("boot-a"), Some(7)), Some("home-a")).unwrap();
    assert_eq!(target.runtime, "runtime-a");
    assert_eq!(target.boot, "boot-a");
    assert_eq!(target.generation, 7);
    assert_eq!(target.home, "home-a");
    assert!(retained_pause_target(None, Some("home-a")).is_none());
    assert!(retained_pause_target(observation(None, Some(7)), Some("home-a")).is_none());
    assert!(retained_pause_target(observation(Some("boot-a"), None), Some("home-a")).is_none());
    assert!(retained_pause_target(observation(Some("boot-a"), Some(7)), None).is_none());
}
