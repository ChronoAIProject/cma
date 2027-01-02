use cma_auth::retirement_custody::Local;
use cma_auth::{access_retirement::*, person_access::StoredAccess};
use Action::*;
use StoredAccess::{Absent, UsedUp, Working};

const SCOPE: Scope<'static> = Scope {
    owner: "owner",
    sandbox: "box",
    issuer: "issuer",
};

fn parent(retiring: bool, managed: bool) -> Recovery {
    Recovery {
        retiring,
        managed,
        owns_work: true,
    }
}

#[test]
fn claim_loss_wins_before_and_after_delete() {
    for claim in [false, true] {
        assert_eq!(
            retirement(Observation::BeforeParent { claim }),
            if claim { ReadParent } else { LostClaim }
        );
        for ended in [false, true] {
            assert_eq!(
                retirement(Observation::AfterDelete { claim, ended }),
                match (claim, ended) {
                    (false, _) => LostClaim,
                    (true, false) => Keep,
                    (true, true) => Settle,
                }
            );
        }
        for access in [None, Some(Working), Some(Absent), Some(UsedUp)] {
            for (actual, retiring, id, covered) in [
                (SCOPE, true, "key", true),
                (
                    Scope {
                        issuer: "other",
                        ..SCOPE
                    },
                    true,
                    "key",
                    false,
                ),
                (
                    Scope {
                        sandbox: "other",
                        ..SCOPE
                    },
                    true,
                    "key",
                    false,
                ),
                (
                    Scope {
                        owner: "other",
                        ..SCOPE
                    },
                    true,
                    "key",
                    false,
                ),
                (SCOPE, false, "key", false),
                (SCOPE, true, "x/y", false),
            ] {
                let expected = match (claim, access, covered) {
                    (false, _, _) => LostClaim,
                    (_, None | Some(Working), _) => Retry,
                    (_, _, false) => Keep,
                    (_, _, true) => EndKey,
                };
                assert_eq!(
                    retirement(Observation::Debt {
                        owner: OwnerAttempt::Hold {
                            reauthorization: true
                        },
                        expected: SCOPE,
                        actual,
                        recovery: parent(retiring, true),
                        id,
                        access,
                        claim
                    }),
                    expected
                );
            }
        }
    }
}

#[test]
fn only_reauthorization_can_reach_the_application() {
    for (owner, expected) in [
        (
            OwnerAttempt::Hold {
                reauthorization: true,
            },
            CheckSeal,
        ),
        (
            OwnerAttempt::Retry {
                reauthorization: true,
            },
            CheckSeal,
        ),
        (
            OwnerAttempt::Hold {
                reauthorization: false,
            },
            Keep,
        ),
        (
            OwnerAttempt::Retry {
                reauthorization: false,
            },
            Keep,
        ),
        (OwnerAttempt::Other, Keep),
        (
            OwnerAttempt::Managed {
                approval_needed: false,
            },
            Keep,
        ),
        (
            OwnerAttempt::Managed {
                approval_needed: true,
            },
            Locate,
        ),
    ] {
        assert_eq!(
            retirement(Observation::Begin {
                owner,
                configured: true
            }),
            expected
        );
        assert_eq!(
            retirement(Observation::Begin {
                owner,
                configured: false
            }),
            Keep
        );
    }
    assert_eq!(retirement(Observation::Parent { present: false }), Keep);
    assert_eq!(
        retirement(Observation::Parent { present: true }),
        ReadAccess
    );
}

#[test]
fn displaced_keys_require_an_exact_debt_and_no_contrary_issuance() {
    for (current, pending, debt, displaced) in [
        (true, false, true, false),
        (false, true, true, false),
        (false, false, false, false),
        (false, false, true, true),
    ] {
        let locate = |id, retiring| {
            let debts = [id];
            retirement(Observation::Locate {
                id,
                local: Local {
                    current: current.then_some(id),
                    pending: pending.then_some(id),
                    debt: if debt { &debts } else { &[] },
                },
                recovery: parent(retiring, true),
            })
        };
        assert_eq!(
            locate("key", false),
            Located {
                displaced,
                named: displaced
            }
        );
        assert_eq!(
            locate("x/y", true),
            Located {
                displaced,
                named: false
            }
        );
        if !displaced {
            assert_eq!(locate("key", true), InspectCustody);
        }
    }
    for (issuance, managed, expected) in [
        (None, true, EndKey),
        (None, false, Keep),
        (Some(None), true, Keep),
        (Some(Some(SCOPE)), true, EndKey),
        (
            Some(Some(Scope {
                owner: "other",
                ..SCOPE
            })),
            true,
            Keep,
        ),
        (
            Some(Some(Scope {
                sandbox: "other",
                ..SCOPE
            })),
            true,
            Keep,
        ),
        (
            Some(Some(Scope {
                issuer: "other",
                ..SCOPE
            })),
            true,
            Keep,
        ),
    ] {
        assert_eq!(
            retirement(Observation::Managed {
                owner: OwnerAttempt::Managed {
                    approval_needed: true
                },
                expected: SCOPE,
                issuance,
                recovery: parent(false, managed),
                displaced: true,
                named: true,
                access: Some(UsedUp),
                claim: true
            }),
            expected
        );
    }
}

#[test]
fn only_a_valid_unleased_owner_row_can_report_exhaustion() {
    assert_eq!(retirement(Observation::Unreadable), Access(None));
    assert_eq!(retirement(Observation::Absent), Access(Some(Absent)));
    let row = |valid, subject| {
        retirement(Observation::Row {
            valid,
            owner: "owner",
            subject,
        })
    };
    assert_eq!(row(false, "owner"), Access(None));
    assert_eq!(row(true, "other"), Access(None));
    assert_eq!(row(true, "owner"), CheckLease);
    let lease = |remaining_nanos| retirement(Observation::Lease { remaining_nanos });
    assert_eq!(lease(None), ReadStored);
    assert_eq!(lease(Some(0)), ReadStored);
    assert_eq!(lease(Some(1)), Access(None));
}

#[test]
fn only_a_named_application_key_and_an_exact_200_succeed() {
    for lengths in [None, Some((0, 1)), Some((1, 0))] {
        assert_eq!(retirement(Observation::Client { lengths, id: "key" }), Keep);
    }
    let client = |id| {
        retirement(Observation::Client {
            lengths: Some((1, 1)),
            id,
        })
    };
    for id in ["", ".", "..", "provided-", "provided-key", "x/y", "x%20"] {
        assert_eq!(client(id), Keep);
    }
    for id in ["key", "a.b", "provided"] {
        assert_eq!(client(id), Delete);
    }
    for status in [None, Some(199), Some(201), Some(204), Some(404), Some(500)] {
        assert_eq!(retirement(Observation::Response { status }), Keep);
    }
    assert_eq!(
        retirement(Observation::Response { status: Some(200) }),
        Ended
    );
}

#[test]
fn every_entry_must_match_the_distinct_sealed_targets() {
    let issue = Issuance {
        operation: "operation",
        digest: "digest",
        generation: 1,
        valid_operation: true,
        valid_digest: true,
        valid_issuer: true,
    };
    let entry = Entry {
        reference: Some((128, false)),
        granted_at_ms: Some(1),
        mint: Some(("operation", "digest")),
        issuance: Some(issue),
    };
    let covered = |entries: &[Entry<'_>], distinct, sealed_owner, sealed_sandbox, same_targets| {
        retirement(Observation::Seal {
            owner: "owner",
            sealed_owner,
            sandbox: "box",
            sealed_sandbox,
            entries,
            distinct,
            same_targets,
        })
    };
    assert_eq!(covered(&[entry], 1, "owner", "box", true), Covered);
    assert_eq!(covered(&[], 0, "owner", "box", true), Keep);
    assert_eq!(covered(&[entry, entry], 1, "owner", "box", true), Keep);
    assert_eq!(covered(&[entry], 1, "other", "box", true), Keep);
    assert_eq!(covered(&[entry], 1, "owner", "other", true), Keep);
    assert_eq!(covered(&[entry], 1, "owner", "box", false), Keep);
    let plain = Entry {
        issuance: None,
        reference: None,
        granted_at_ms: None,
        mint: None,
    };
    assert_eq!(covered(&[plain], 1, "owner", "box", true), Covered);
    for bad in [
        Entry {
            mint: Some(("other", "digest")),
            ..entry
        },
        Entry {
            mint: Some(("operation", "other")),
            ..entry
        },
        Entry {
            issuance: None,
            ..entry
        },
        Entry {
            reference: Some((0, false)),
            ..entry
        },
        Entry {
            reference: Some((129, false)),
            ..entry
        },
        Entry {
            reference: Some((1, true)),
            ..entry
        },
        Entry {
            granted_at_ms: Some(0),
            ..entry
        },
    ] {
        assert_eq!(covered(&[plain, bad], 2, "owner", "box", true), Keep);
    }
    for bad in [
        Issuance {
            generation: 0,
            ..issue
        },
        Issuance {
            generation: i64::MAX as u64 + 1,
            ..issue
        },
        Issuance {
            valid_operation: false,
            ..issue
        },
        Issuance {
            valid_digest: false,
            ..issue
        },
        Issuance {
            valid_issuer: false,
            ..issue
        },
    ] {
        let bad = Entry {
            issuance: Some(bad),
            ..entry
        };
        assert_eq!(covered(&[bad, plain], 2, "owner", "box", true), Keep);
    }
}

#[test]
fn both_final_checks_require_the_same_owner_answer_even_without_begin() {
    for claim in [false, true] {
        for access in [None, Some(Working), Some(Absent), Some(UsedUp)] {
            for (owner, debt, managed) in [
                (OwnerAttempt::Other, false, false),
                (
                    OwnerAttempt::Hold {
                        reauthorization: false,
                    },
                    false,
                    false,
                ),
                (
                    OwnerAttempt::Retry {
                        reauthorization: false,
                    },
                    false,
                    false,
                ),
                (
                    OwnerAttempt::Managed {
                        approval_needed: false,
                    },
                    false,
                    false,
                ),
                (
                    OwnerAttempt::Hold {
                        reauthorization: true,
                    },
                    true,
                    false,
                ),
                (
                    OwnerAttempt::Retry {
                        reauthorization: true,
                    },
                    true,
                    false,
                ),
                (
                    OwnerAttempt::Managed {
                        approval_needed: true,
                    },
                    false,
                    true,
                ),
            ] {
                let expected = |assent| match (claim, assent, access) {
                    (false, _, _) => LostClaim,
                    (_, false, _) => Keep,
                    (_, _, None | Some(Working)) => Retry,
                    _ => EndKey,
                };
                assert_eq!(
                    retirement(Observation::Debt {
                        owner,
                        expected: SCOPE,
                        actual: SCOPE,
                        recovery: parent(true, true),
                        id: "key",
                        access,
                        claim,
                    }),
                    expected(debt)
                );
                assert_eq!(
                    retirement(Observation::Managed {
                        owner,
                        expected: SCOPE,
                        issuance: None,
                        recovery: parent(false, true),
                        displaced: true,
                        named: true,
                        access,
                        claim,
                    }),
                    expected(managed)
                );
            }
        }
    }
}
