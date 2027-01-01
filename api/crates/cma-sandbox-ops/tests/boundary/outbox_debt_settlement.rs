use cma_sandbox_ops::outbox_debt_settlement_rules::*;
use cma_sandbox_ops::outbox_retire_plan_rules::{
    RetirementOriginIdentity, RetirementPlanLink, RetirementResourceKind,
};
use cma_types::{
    CompensationDebtKind::{
        self, ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup,
    },
    OutboxStatus,
};

const KINDS: [CompensationDebtKind; 4] = [
    CredentialRevoke,
    ChannelUnbind,
    HomeStorageRelease,
    PoolClaimCleanup,
];

fn link(operation: &str, fence: u64) -> RetirementPlanLink<'_> {
    RetirementPlanLink { operation, fence }
}

#[test]
fn debt_is_settled_rule() {
    assert!(debt_is_settled(OutboxStatus::Settled));
    for open in [
        OutboxStatus::GuardPending,
        OutboxStatus::Pending,
        OutboxStatus::DeadLetter,
    ] {
        assert!(!debt_is_settled(open));
    }
}

#[test]
fn same_debt_kind_rule() {
    for stored in KINDS {
        for expected in KINDS {
            assert_eq!(same_debt_kind(stored, expected), stored == expected);
        }
    }
}

#[test]
fn debt_reference_fence_rule() {
    assert!(debt_reference_fence(7, 7));
    assert!(!debt_reference_fence(6, 7));
    assert!(!debt_reference_fence(8, 7));
}

#[test]
fn preemption_names_rule() {
    let (guard, retire) = (link("create", 7), link("retire", 10));
    assert!(preemption_names(guard, guard, retire, retire));
    for (stored_guard, stored_retire) in [
        (link("other", 7), retire),
        (link("create", 8), retire),
        (guard, link("other", 10)),
        (guard, link("retire", 9)),
    ] {
        assert!(!preemption_names(
            stored_guard,
            guard,
            stored_retire,
            retire
        ));
    }
}

#[test]
fn reserved_debt_rule() {
    let expected = ReservedDebt {
        kind: HomeStorageRelease,
        fence: 8,
        sandbox: "sandbox",
        owner: "owner",
    };
    assert!(reserved_debt(false, expected, expected));
    assert!(!reserved_debt(true, expected, expected));
    for stored in [
        ReservedDebt {
            kind: CredentialRevoke,
            ..expected
        },
        ReservedDebt {
            fence: 9,
            ..expected
        },
        ReservedDebt {
            sandbox: "other",
            ..expected
        },
        ReservedDebt {
            owner: "other",
            ..expected
        },
    ] {
        assert!(!reserved_debt(false, stored, expected));
    }
}

#[test]
fn reservations_complete_rule() {
    assert!(reservations_complete(0, 8, 8));
    assert!(reservations_complete(2, 8, 10));
    assert!(!reservations_complete(1, 8, 10));
    assert!(!reservations_complete(3, 8, 10));
    assert!(!reservations_complete(0, 9, 8));
}

#[test]
fn external_settlement_rule() {
    let home = |evidence, valid| {
        external_settlement(
            "evidence",
            ExternalEvidence::Home(Some(HomeFinality { evidence, valid })),
        )
    };
    assert!(home("evidence", true));
    assert!(!home("evidence", false));
    assert!(!home("other", true));
    assert!(!external_settlement(
        "evidence",
        ExternalEvidence::Home(None)
    ));
    assert!(!external_settlement(
        "evidence",
        ExternalEvidence::Unpayable
    ));
    for (reservation, group) in [(false, false), (true, false), (false, true), (true, true)] {
        let evidence = ExternalEvidence::Other { reservation, group };
        assert_eq!(
            external_settlement("evidence", evidence),
            !reservation && !group
        );
    }
}

#[test]
fn undispatched_guard_settles_rule() {
    let settles = |link, retirement| {
        undispatched_guard_settles(CredentialRevoke, true, false, link, 7, retirement)
    };
    let retire = link("retire", 8);
    assert!(settles(None, None));
    assert!(settles(None, Some(retire)));
    assert!(settles(Some(retire), None));
    assert!(settles(Some(retire), Some(retire)));
    assert!(!settles(Some(link("retire", 7)), None));
    assert!(!settles(Some(link("other", 8)), Some(retire)));
    assert!(!settles(Some(link("retire", 9)), Some(retire)));
    for kind in [ChannelUnbind, HomeStorageRelease, PoolClaimCleanup] {
        assert!(!undispatched_guard_settles(
            kind, true, false, None, 7, None
        ));
    }
    let credential = CredentialRevoke;
    assert!(!undispatched_guard_settles(
        credential, false, false, None, 7, None
    ));
    assert!(!undispatched_guard_settles(
        credential, true, true, None, 7, None
    ));
}

#[test]
fn debt_successor_rule() {
    let identity = RetirementOriginIdentity {
        kind: RetirementResourceKind::Sandbox,
        resource: "sandbox",
        sandbox: "sandbox",
        owner: "owner",
    };
    let named = link("retire", 8);
    let destination = DebtDestination {
        identity,
        link: named,
    };
    assert!(debt_successor(named, destination, None));
    assert!(debt_successor(named, destination, Some(destination)));
    assert!(!debt_successor(link("other", 8), destination, None));
    assert!(!debt_successor(link("retire", 9), destination, None));
    for asking in [
        DebtDestination {
            link: link("retire", 9),
            ..destination
        },
        DebtDestination {
            link: link("other", 8),
            ..destination
        },
        DebtDestination {
            identity: RetirementOriginIdentity {
                kind: RetirementResourceKind::Agent,
                ..identity
            },
            ..destination
        },
        DebtDestination {
            identity: RetirementOriginIdentity {
                resource: "other",
                ..identity
            },
            ..destination
        },
        DebtDestination {
            identity: RetirementOriginIdentity {
                sandbox: "other",
                ..identity
            },
            ..destination
        },
        DebtDestination {
            identity: RetirementOriginIdentity {
                owner: "other",
                ..identity
            },
            ..destination
        },
    ] {
        assert!(!debt_successor(named, destination, Some(asking)));
    }
}

#[test]
fn no_effect_proof_rule() {
    let expected = NoEffectClaim {
        kind: ChannelUnbind,
        evidence: "evidence",
        owner: "owner",
        sandbox: "sandbox",
        link: link("retire", 8),
    };
    let other_kind = NoEffectClaim {
        kind: HomeStorageRelease,
        ..expected
    };
    let proof = |stored: &[NoEffectClaim<'_>]| no_effect_proof(stored, expected);
    assert_eq!(proof(&[]), NoEffectProof::Missing);
    assert_eq!(proof(&[other_kind]), NoEffectProof::Missing);
    assert_eq!(proof(&[other_kind, expected]), NoEffectProof::Proved);
    assert_eq!(proof(&[expected, expected]), NoEffectProof::Unresolved);
    for stored in [
        NoEffectClaim {
            evidence: "other",
            ..expected
        },
        NoEffectClaim {
            owner: "other",
            ..expected
        },
        NoEffectClaim {
            sandbox: "other",
            ..expected
        },
        NoEffectClaim {
            link: link("other", 8),
            ..expected
        },
        NoEffectClaim {
            link: link("retire", 9),
            ..expected
        },
    ] {
        assert_eq!(proof(&[stored]), NoEffectProof::Unresolved);
    }
}
