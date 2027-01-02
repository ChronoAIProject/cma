use cma_auth::{
    access_publication::{
        publication, Action, Binding, Issued, MarkFence, MarkRead, Observation, Return, Transaction,
    },
    person_access::{RowState, StoredAccess},
    SignInSubject,
};

#[test]
fn only_a_proven_displacement_permits_return() {
    let prior = RowState::Row {
        incarnation: "old",
        revision: 7,
    };
    let expected = SignInSubject::Current {
        incarnation: "old",
        revision: 7,
    };
    let moved = RowState::Row {
        incarnation: "old",
        revision: 8,
    };
    let decide = |pending, read, owner, valid, stored| {
        publication(Observation::Readback {
            offered: "new",
            pending,
            read,
            owner,
            valid,
            stored,
        })
    };
    assert_eq!(decide(None, None, true, true, None), Action::Unavailable);
    assert_eq!(
        decide(
            Some(SignInSubject::Unfenced),
            Some(prior),
            true,
            true,
            Some("new")
        ),
        Action::Unavailable
    );
    assert_eq!(
        decide(None, Some(prior), false, true, None),
        Action::Unavailable
    );
    assert_eq!(
        decide(None, Some(prior), true, false, Some("new")),
        Action::Unavailable
    );
    assert_eq!(
        decide(None, Some(RowState::Absent), false, false, None),
        Action::GiveBack
    );
    assert_eq!(
        decide(Some(expected), Some(prior), true, true, Some("new")),
        Action::Keep
    );
    assert_eq!(
        decide(Some(expected), Some(prior), true, true, Some("other")),
        Action::Unavailable
    );
    assert_eq!(
        decide(Some(expected), Some(moved), true, true, Some("other")),
        Action::GiveBack
    );
    assert_eq!(
        decide(Some(SignInSubject::Absent), Some(moved), true, true, None),
        Action::Unavailable
    );
    assert_eq!(
        decide(Some(expected), Some(RowState::Absent), false, false, None),
        Action::GiveBack
    );
    for (refused, uncertain, expected) in [
        (true, true, Action::Reconcile),
        (true, false, Action::Reconcile),
        (false, true, Action::Pending),
        (false, false, Action::WakeAndRead),
    ] {
        assert_eq!(
            publication(Observation::Write { refused, uncertain }),
            expected
        );
    }
    let winner = |owner, stored, incarnation, pair| {
        publication(Observation::Winner {
            owner,
            stored,
            incarnation,
            pair,
        })
    };
    use Action::{Accept, CheckAccess, Unavailable};
    let working = Some(StoredAccess::Working);
    assert_eq!(winner(false, None, true, true), Unavailable);
    assert_eq!(winner(false, working, true, true), Unavailable);
    assert_eq!(winner(true, None, true, true), CheckAccess { wake: true });
    assert_eq!(winner(true, None, false, true), CheckAccess { wake: false });
    assert_eq!(winner(true, None, true, false), CheckAccess { wake: false });
    assert_eq!(winner(true, working, false, false), Accept);
    assert_eq!(
        winner(true, Some(StoredAccess::UsedUp), false, false),
        Unavailable
    );
}

#[test]
fn a_mark_and_an_exact_condition_are_both_required() {
    assert_eq!(
        publication(Observation::Unsupported { writing: false }),
        Action::Unavailable
    );
    assert_eq!(
        publication(Observation::Unsupported { writing: true }),
        Action::Refuse
    );
    for (stage, owner, present, text, expected) in [
        (MarkRead::Initial, false, true, None, Action::InvalidOwner),
        (MarkRead::Initial, true, true, None, Action::InvalidMark),
        (MarkRead::Initial, true, true, Some(""), Action::InvalidMark),
        (
            MarkRead::Initial,
            true,
            true,
            Some("mark"),
            Action::CheckStanding,
        ),
        (MarkRead::Memory, true, true, Some("mark"), Action::UseMark),
        (MarkRead::Memory, true, false, None, Action::CreateMark),
        (MarkRead::Initial, true, false, None, Action::CreateMark),
        (MarkRead::Winner, true, false, None, Action::Unavailable),
        (MarkRead::Winner, true, true, Some("other"), Action::UseMark),
    ] {
        assert_eq!(
            publication(Observation::Mark {
                owner: "owner",
                stored: Some(owner.then_some("owner")),
                present,
                text,
                stage
            }),
            expected
        );
    }
    for (closed, reuse, expected) in [
        (true, true, Action::Closed),
        (true, false, Action::Closed),
        (false, true, Action::UseMark),
        (false, false, Action::CreateMark),
    ] {
        assert_eq!(
            publication(Observation::Admission { closed, reuse }),
            expected
        );
    }
    use SignInSubject::{Absent, Current, Unfenced};
    let row = Current {
        incarnation: "a",
        revision: 3,
    };
    for (mark, handle, expected, answer) in [
        ("mark", true, row, Action::TakeFence),
        ("", true, Absent, Action::Refuse),
        ("mark", false, row, Action::Refuse),
        ("mark", true, Unfenced, Action::Refuse),
    ] {
        assert_eq!(
            publication(Observation::Prepare {
                mark,
                handle,
                expected
            }),
            answer
        );
    }
    for (now, closed, expected, answer) in [
        (None, None, row, Action::Refuse),
        (Some("other"), Some(false), row, Action::Refuse),
        (Some("old"), Some(false), Unfenced, Action::Refuse),
        (Some("old"), None, row, Action::CheckStanding),
        (Some("old"), Some(true), row, Action::Refuse),
        (Some("old"), Some(false), row, Action::Write(row)),
        (Some("old"), Some(false), Absent, Action::Write(Absent)),
    ] {
        assert_eq!(
            publication(Observation::Fence {
                before: "old",
                fence: MarkFence::Stored(now),
                closed,
                expected
            }),
            answer
        );
    }
}

#[test]
fn a_retryable_admission_is_a_definitely_refused_publication() {
    for (outcome, at_admission, at_publication) in [
        (Transaction::Written, Action::Commit, Action::Commit),
        (Transaction::Committed, Action::Confirmed, Action::Confirmed),
        (
            Transaction::Uncertain,
            Action::Unavailable,
            Action::Unavailable,
        ),
        (Transaction::Refused, Action::Closed, Action::Refuse),
        (Transaction::Invalid, Action::Invalid, Action::Refuse),
        (
            Transaction::ConfirmedRetry,
            Action::RetryTransaction,
            Action::Refuse,
        ),
    ] {
        assert_eq!(
            publication(Observation::Finish {
                admission: true,
                outcome
            }),
            at_admission
        );
        assert_eq!(
            publication(Observation::Finish {
                admission: false,
                outcome
            }),
            at_publication
        );
    }
}

#[test]
fn binding_text_has_exact_ascii_limits() {
    use cma_auth::access_publication::binding_bytes_are_graphic;
    assert!(binding_bytes_are_graphic(b""));
    assert!(binding_bytes_are_graphic(b"!~"));
    for byte in 0..=255 {
        assert_eq!(
            binding_bytes_are_graphic(&[b'x', byte, b'y']),
            byte.is_ascii_graphic()
        );
    }
}

#[test]
fn the_pair_outlives_an_unusable_first_token() {
    assert_eq!(
        publication(Observation::Binding {
            id: b"..",
            purpose: Binding::Returning { endpoint: false }
        }),
        Action::Unavailable
    );
    let good = Issued {
        error: false,
        refresh: false,
        token_type: b"bEaReR",
        lifetime: 300,
        token: b"x",
        scopes: &["openid", "profile", "email", "roles", "proxy"],
        services: &["one", "two"],
        limited: Some(false),
        expiry: Some(true),
    };
    let created = |id: &'static str, issued| {
        publication(Observation::Binding {
            id: id.as_bytes(),
            purpose: Binding::Created(issued),
        })
    };
    for id in ["", ".", "..", "a b", "é"] {
        assert_eq!(created(id, Some(good)), Action::NoPair);
        assert_eq!(
            publication(Observation::Binding {
                id: id.as_bytes(),
                purpose: Binding::Returning { endpoint: true }
            }),
            Action::Invalid
        );
    }
    let inspect = |id| {
        publication(Observation::Binding {
            id,
            purpose: Binding::Inspect,
        })
    };
    assert_eq!(inspect(b".."), Action::NoPair);
    assert_eq!(inspect(b"id"), Action::CheckToken);
    let early = Issued {
        expiry: None,
        ..good
    };
    assert_eq!(created("id", Some(early)), Action::CheckExpiry);
    let invalid = Issued {
        error: true,
        ..early
    };
    assert_eq!(created("id", Some(invalid)), Action::Reconcile);
    assert_eq!(created("id", None), Action::Reconcile);
    assert_eq!(created("id", Some(good)), Action::Accept);
    assert_eq!(
        created(
            "id",
            Some(Issued {
                lifetime: 1,
                ..good
            })
        ),
        Action::Accept
    );
    assert_eq!(
        created(
            "id",
            Some(Issued {
                expiry: Some(false),
                ..good
            })
        ),
        Action::NoPair
    );
    for damaged in [
        Issued {
            error: true,
            ..good
        },
        Issued {
            refresh: true,
            ..good
        },
        Issued {
            token_type: b"Basic",
            ..good
        },
        Issued {
            lifetime: 0,
            ..good
        },
        Issued {
            lifetime: 301,
            ..good
        },
        Issued { token: b"", ..good },
        Issued {
            token: b"x y",
            ..good
        },
        Issued {
            scopes: &["openid", "profile", "email", "roles", "proxy", "extra"],
            ..good
        },
        Issued {
            scopes: &["openid", "profile", "email", "roles", "roles"],
            ..good
        },
        Issued {
            services: &["one", ""],
            ..good
        },
        Issued {
            limited: None,
            ..good
        },
        Issued {
            limited: Some(true),
            expiry: Some(false),
            ..good
        },
    ] {
        assert_eq!(created("id", Some(damaged)), Action::Reconcile);
    }
    assert_eq!(
        publication(Observation::Binding {
            id: b"id",
            purpose: Binding::Returning { endpoint: true }
        }),
        Action::PrepareReturn
    );
}

#[test]
fn only_a_matching_receipt_can_open_an_envelope() {
    assert_eq!(
        publication(Observation::Receipt {
            owner: true,
            lease: None
        }),
        Action::ReadDecoded
    );
    assert_eq!(
        publication(Observation::Receipt {
            owner: false,
            lease: None
        }),
        Action::Unavailable
    );
    for (owner, lease) in [(false, true), (true, false), (false, false)] {
        assert_eq!(
            publication(Observation::Receipt {
                owner,
                lease: Some(lease)
            }),
            Action::Unavailable
        );
    }
    assert_eq!(
        publication(Observation::Receipt {
            owner: true,
            lease: Some(true)
        }),
        Action::Read {
            status: "running",
            step: "verify_no_residue"
        }
    );
    for (rows, owner, id, key, expected) in [
        (None, None, false, false, Action::Unavailable),
        (Some(0), None, false, false, Action::Done),
        (Some(1), None, false, false, Action::Unavailable),
        (Some(1), Some(false), false, false, Action::InvalidOwner),
        (Some(1), Some(true), false, false, Action::Done),
        (Some(1), Some(true), false, true, Action::Invalid),
        (Some(1), Some(true), true, false, Action::Open),
        (Some(1), Some(true), true, true, Action::Open),
        (Some(2), Some(true), true, true, Action::Unavailable),
    ] {
        assert_eq!(
            publication(Observation::Selection {
                rows,
                owner: "owner",
                stored: owner.map(|same| same.then_some("owner")),
                id,
                key
            }),
            expected
        );
    }
    for error in [
        "InvalidEncoding",
        "InconsistentComponents",
        "InvalidComponent",
        "PublicKeyIsMissing",
        "VersionNotSupported",
        "WrongAlgorithm",
        "TooSmall",
        "TooLarge",
    ] {
        assert_eq!(
            publication(Observation::KeyRejected(error)),
            Action::Invalid
        );
    }
    for other in ["", "InvalidEncoding ", "Unspecified", "failed RNG"] {
        assert_eq!(
            publication(Observation::KeyRejected(other)),
            Action::Unavailable
        );
    }
    for (status, expected) in [
        (Return::Found, Action::Delete),
        (Return::Missing, Action::Done),
        (Return::Attempted, Action::Done),
        (Return::Malformed, Action::Warn),
        (Return::Unavailable, Action::Unavailable),
    ] {
        assert_eq!(publication(Observation::Return(status)), expected);
    }
}

#[test]
fn replacement_needs_a_valid_unleased_owner_and_room_in_both_counters() {
    use Action::{Insert, Invalid, Reconcile, Replace};
    use StoredAccess::{Absent, UsedUp, Working};
    let limit = i64::MAX as u64;
    let offer = |stored, owner, leased, valid, revision, generation| {
        publication(Observation::Offer {
            stored,
            owner,
            leased,
            valid,
            revision,
            generation,
        })
    };
    assert_eq!(offer(Absent, false, false, true, 0, 0), Insert);
    assert_eq!(offer(Working, true, false, true, 1, 1), Reconcile);
    assert_eq!(offer(UsedUp, false, false, false, 1, 1), Reconcile);
    assert_eq!(offer(UsedUp, true, true, false, 1, 1), Reconcile);
    assert_eq!(offer(UsedUp, true, false, false, limit, 1), Invalid);
    assert_eq!(offer(UsedUp, true, false, true, limit, 1), Reconcile);
    assert_eq!(offer(UsedUp, true, false, true, 1, limit), Reconcile);
    assert_eq!(
        offer(UsedUp, true, false, true, limit - 1, 1),
        Replace {
            revision: limit,
            generation: 2
        }
    );
}
