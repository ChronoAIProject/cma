use cma_core_store::operation_rules::startup_claim_rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::WorktreeStatus, OpExecPhase};

const FREE: &str = "startup-unclaimed";

fn stored(owner: &str, until_ms: i64) -> StoredStartup<'_> {
    StoredStartup {
        kind: MajorOpKind::StartAgent,
        id: "start-1",
        owner,
        until_ms,
    }
}

#[test]
fn a_live_startup_opens_only_with_the_end() {
    for owner in ["member-a", FREE, "", "member-b"] {
        assert_eq!(
            claim_access(&stored(owner, 10), 10, "member-a", FREE),
            ClaimAccess::Expired
        );
    }
    for owner in ["member-a", FREE, ""] {
        assert_eq!(
            claim_access(&stored(owner, 11), 10, "member-a", FREE),
            ClaimAccess::Refused
        );
    }
    assert_eq!(
        claim_access(&stored("member-b", 11), 10, "member-a", FREE),
        ClaimAccess::EndedMember
    );
    for startup in [
        StoredStartup {
            id: "",
            ..stored("member-b", 10)
        },
        StoredStartup {
            kind: MajorOpKind::RestartAgent,
            ..stored("member-b", 10)
        },
    ] {
        assert_eq!(
            claim_access(&startup, 10, "member-a", FREE),
            ClaimAccess::Refused
        );
    }
}

#[test]
fn a_startup_keeps_who_held_it() {
    for (owner, base, custody) in [
        (FREE, "", ClaimCustody::Waited),
        (FREE, "abc", ClaimCustody::First),
        ("member-a", "", ClaimCustody::Own),
        ("member-b", "abc", ClaimCustody::Other),
        ("", "", ClaimCustody::Other),
    ] {
        assert_eq!(claim_custody(owner, "member-a", FREE, base), custody);
    }
}

#[test]
fn a_retry_claims_only_an_untouched_startup() {
    assert!(retry_admitted(false, false, "abc") && retry_admitted(true, true, ""));
    assert!(!retry_admitted(true, false, "") && !retry_admitted(true, true, "abc"));
}

#[test]
fn a_finished_first_command_ends_the_claim() {
    assert!(first_command_waits(false, false) && first_command_waits(true, true));
    assert!(!first_command_waits(true, false));
}

#[test]
fn only_a_creating_worktree_is_claimed() {
    use WorktreeStatus::*;
    for (status, unstarted) in [
        (Creating, true),
        (Ready, false),
        (Failed, false),
        (Removed, false),
    ] {
        assert_eq!(worktree_unstarted(status), unstarted, "{status:?}");
    }
}

const ADMITTED: UnclaimedLease = UnclaimedLease {
    fence: 2,
    origin: 2,
    phase: OpExecPhase::Executing,
    deadline_ms: 90,
};

#[test]
fn an_unclaimed_startup_gets_its_first_lease() {
    assert_eq!(assigned_terms(&ADMITTED, 10, 5, None), Ok((15, 90)));
    assert_eq!(assigned_terms(&ADMITTED, 10, 5, Some(60)), Ok((15, 70)));
    for lease in [
        UnclaimedLease {
            fence: 0,
            origin: 0,
            ..ADMITTED
        },
        UnclaimedLease {
            origin: 1,
            ..ADMITTED
        },
        UnclaimedLease {
            phase: OpExecPhase::FencingRollback,
            ..ADMITTED
        },
    ] {
        assert_eq!(
            assigned_terms(&lease, 10, 5, None),
            Err(AssignRefusal::NotAdmitted)
        );
    }
    assert_eq!(
        assigned_terms(&ADMITTED, i64::MAX, 5, Some(60)),
        Err(AssignRefusal::Lease)
    );
    assert_eq!(
        assigned_terms(&ADMITTED, i64::MAX - 5, 5, Some(60)),
        Err(AssignRefusal::Deadline)
    );
    // Both ends are too late: the lease is named first.
    assert_eq!(
        assigned_terms(&ADMITTED, i64::MAX, 1, Some(1)),
        Err(AssignRefusal::Lease)
    );
}

#[test]
fn a_waiting_startup_gets_its_whole_budget() {
    let change = |custody, lease: &_| lease_change(custody, lease, 10, 5, 60);
    let assigned = |deadline_ms| {
        Ok(LeaseChange::Assign {
            until_ms: 15,
            deadline_ms,
        })
    };
    assert_eq!(change(ClaimCustody::First, &ADMITTED), assigned(90));
    assert_eq!(change(ClaimCustody::Waited, &ADMITTED), assigned(70));
    // A held startup has a later fence than its admission.
    let held = UnclaimedLease {
        fence: 3,
        ..ADMITTED
    };
    assert_eq!(change(ClaimCustody::Own, &held), Ok(LeaseChange::Reacquire));
    assert_eq!(
        change(ClaimCustody::Other, &held),
        Ok(LeaseChange::TakeOver)
    );
    for custody in [ClaimCustody::First, ClaimCustody::Waited] {
        assert_eq!(change(custody, &held), Err(AssignRefusal::NotAdmitted));
    }
    let late = lease_change(ClaimCustody::Waited, &ADMITTED, i64::MAX - 5, 5, 60);
    assert_eq!(late, Err(AssignRefusal::Deadline));
    let both = lease_change(ClaimCustody::Waited, &ADMITTED, i64::MAX, 1, 1);
    assert_eq!(both, Err(AssignRefusal::Lease));
}

#[test]
fn a_later_attempt_keeps_what_the_first_saw() {
    use ClaimCustody::*;
    for custody in [First, Waited, Own, Other] {
        assert!(observation_stands(None, custody, 10));
        assert!(observation_stands(Some((true, 11)), custody, 10));
        assert!(!observation_stands(Some((false, 11)), custody, 10));
        let waited = custody == Waited;
        assert_eq!(observation_stands(Some((true, 10)), custody, 10), waited);
    }
}

#[test]
fn a_due_startup_meets_every_condition() {
    let served = [7, 9];
    let asked = AskedClaim {
        agent: "agent",
        sandbox: "sandbox",
        shard: 7,
        served: &served,
        member: "member-a",
        now: "2027-01-02T00:00:00Z",
        retry_revision: Some(4),
    };
    let terms = due_terms(&asked, FREE);
    assert_eq!(
        (terms.agent, terms.sandbox, terms.shard),
        ("agent", "sandbox", 7)
    );
    assert_eq!((terms.served, terms.revision), (&served[..], Some(4)));
    assert_eq!((terms.status, terms.kind), ("starting", "start_agent"));
    let cleanups = (
        "owned_workspace_cleanup_admission_v1",
        "channel_reuse_cleanup_execution",
    );
    assert_eq!(terms.cleanups, cleanups);
    assert_eq!(
        (terms.ready_by, terms.closed_owners),
        (asked.now, ("member-a", FREE))
    );
}

#[test]
fn a_claim_is_counted_on_the_row_that_was_read() {
    let pin = startup_pin("agent", 7, 4, "lease");
    assert_eq!((pin.agent, pin.status, pin.fence), ("agent", "starting", 7));
    assert_eq!((pin.revision, pin.lease, pin.counted), (4, "lease", 1));
}

type Facts = ClaimFacts<'static, &'static str, &'static str, &'static str, &'static str, char>;
type Step = ClaimStep<'static, &'static str, &'static str, &'static str, &'static str, char>;
const ROW: &&str = &"row";
const PARENTS: &&str = &"parents";
const COMMAND: &&str = &"command";
const LEASE: &&str = &"lease";
const UNSEEN: Facts = ClaimFacts {
    startup: None,
    access: ClaimAccess::EndedMember,
    custody: ClaimCustody::Other,
    member_ended: None,
    parents: None,
    observed: None,
    retry_admitted: true,
    first_command: None,
    receiver: None,
    worktree_unstarted: true,
    parents_pinned: None,
    claim_pinned: None,
    lease: None,
    park: Some('p'),
    past_park: None,
    owner_named: false,
    written: None,
};

/// Carry out every step with a good answer, and refuse at the named one.
fn walk(start: Facts, refused_at: Option<usize>) -> Vec<Step> {
    let (mut seen, mut steps) = (start, Vec::new());
    loop {
        let good = refused_at != Some(steps.len());
        let step = claim_step(&seen);
        steps.push(step);
        match step {
            ClaimStep::ReadStartup => seen.startup = Some(good.then_some(ROW)),
            ClaimStep::ReadMember(_) => seen.member_ended = Some(good),
            ClaimStep::ReadParents(_) => seen.parents = Some(good.then_some(PARENTS)),
            ClaimStep::Observe(..) => seen.observed = Some(good),
            ClaimStep::ReadFirstCommand(_) => seen.first_command = Some((COMMAND, good)),
            ClaimStep::FenceReceiver(_) => seen.receiver = Some(good),
            ClaimStep::PinParents(_) => seen.parents_pinned = Some(good),
            ClaimStep::PinClaim(_) => seen.claim_pinned = Some(good),
            ClaimStep::ChangeLease(_) => seen.lease = Some(LEASE),
            ClaimStep::ReadPark(..) => seen.past_park = Some(good),
            ClaimStep::NameOwner(_) => seen.owner_named = true,
            ClaimStep::AssignMember(..) | ClaimStep::ReplaceLease(..) => seen.written = Some(good),
            ClaimStep::Claimed(..) | ClaimStep::Refused => return steps,
        }
    }
}

#[test]
fn a_claim_takes_every_step_in_one_order() {
    use ClaimStep::*;
    let all = [
        ReadStartup,
        ReadMember(ROW),
        ReadParents(ROW),
        Observe(ROW, PARENTS),
        ReadFirstCommand(ROW),
        FenceReceiver(ROW),
        PinParents(PARENTS),
        PinClaim(ROW),
        ChangeLease(ROW),
        ReadPark('p', ROW, PARENTS, LEASE),
        NameOwner(ROW),
        ReplaceLease(ROW, LEASE),
        Claimed(ROW, PARENTS, COMMAND, LEASE),
    ];
    assert_eq!(walk(UNSEEN, None), all);
    // A new lease and a named owner can only fail as errors of the caller.
    for refused in (0..12).filter(|step| ![8, 10].contains(step)) {
        let ended = [&all[..=refused], &[Refused]].concat();
        assert_eq!(walk(UNSEEN, Some(refused)), ended);
    }
    for custody in [ClaimCustody::First, ClaimCustody::Waited] {
        let access = ClaimAccess::Expired;
        let steps = walk(
            Facts {
                access,
                custody,
                park: None,
                ..UNSEEN
            },
            None,
        );
        let end = [
            AssignMember(ROW, LEASE),
            Claimed(ROW, PARENTS, COMMAND, LEASE),
        ];
        assert_eq!(steps, [&all[..1], &all[2..9], &end[..]].concat());
    }
    let refused = |start| walk(start, None);
    let access = ClaimAccess::Refused;
    assert_eq!(refused(Facts { access, ..UNSEEN }), [ReadStartup, Refused]);
    let retry = refused(Facts {
        retry_admitted: false,
        ..UNSEEN
    });
    assert_eq!(retry, [&all[..4], &[Refused]].concat());
    let started = refused(Facts {
        worktree_unstarted: false,
        ..UNSEEN
    });
    assert_eq!(started, [&all[..6], &[Refused]].concat());
}

#[test]
fn a_member_looks_only_inside_its_own_scope() {
    let scope = ClaimScope {
        placed: true,
        protocol: 3,
        member: "member",
        local: Some("member"),
    };
    let admits = |scope: ClaimScope<'_>| claim_scope_admits(&scope, 3, "unclaimed");
    assert!(admits(scope));
    assert!(admits(ClaimScope {
        local: None,
        ..scope
    }));
    for refused in [
        ClaimScope {
            placed: false,
            ..scope
        },
        ClaimScope {
            protocol: 2,
            ..scope
        },
        ClaimScope {
            protocol: 4,
            ..scope
        },
        ClaimScope {
            local: Some("other"),
            ..scope
        },
        ClaimScope {
            member: "",
            local: None,
            ..scope
        },
        ClaimScope {
            member: "",
            local: Some(""),
            ..scope
        },
        ClaimScope {
            member: "unclaimed",
            local: None,
            ..scope
        },
        ClaimScope {
            member: "unclaimed",
            local: Some("unclaimed"),
            ..scope
        },
    ] {
        assert!(!admits(refused), "{refused:?}");
    }
}
