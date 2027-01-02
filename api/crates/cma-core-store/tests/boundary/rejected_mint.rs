use cma_core_store::retained_provider_readback::{
    rejected_mint_rules::*, revive_issuance_rules::IssuedCredentialSource,
};
use cma_kit_mongo::transactions::CommitResolution;

const MINT: MintedCredential<'_> = MintedCredential {
    prepared: true,
    state: LateMintState::Unknown,
    sandboxes: ("sbx_one", "sbx_one"),
    owners: ("owner", "owner"),
    generations: (1, 1),
    source: IssuedCredentialSource::Managed,
    key_valid: true,
};

#[test]
fn a_refused_credential_belongs_to_its_own_request() {
    assert!(rejected_mint_bound(MINT));
    let changes: [fn(&mut MintedCredential<'_>); 7] = [
        |mint| mint.prepared = false,
        |mint| mint.state = LateMintState::Accepted,
        |mint| mint.sandboxes.1 = "sbx_two",
        |mint| mint.owners.1 = "other",
        |mint| mint.generations.1 = 2,
        |mint| mint.source = IssuedCredentialSource::Provided("supplied"),
        |mint| mint.key_valid = false,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let mut mint = MINT;
        change(&mut mint);
        assert!(!rejected_mint_bound(mint), "{place}");
    }
}

#[test]
fn a_stored_late_key_keeps_its_place() {
    assert!(late_key_free(false, None, "key"));
    assert!(late_key_free(true, Some("key"), "key"));
    assert!(!late_key_free(true, Some("other"), "key"));
    assert!(!late_key_free(true, None, "key"));
}

#[test]
fn a_used_credential_is_never_revoked() {
    let custody = rejected_mint_custody;
    assert_eq!(custody(true, None), MintCustody::ReadCredential);
    assert_eq!(custody(true, Some(false)), MintCustody::Unaccepted);
    assert_eq!(custody(true, Some(true)), MintCustody::Taken);
    for stored in [None, Some(false), Some(true)] {
        assert_eq!(custody(false, stored), MintCustody::Taken);
    }
}

#[test]
fn an_unknown_commit_is_only_read() {
    type End = LateKeyEnd<u8, u8, u8>;
    let next = |end: End| late_key_next(end);
    let sent = |outcome| {
        late_key_next(End::Sent {
            outcome,
            issuance: 1,
        })
    };
    assert_eq!(next(End::NoQueue), LateKeyNext::Settled);
    assert_eq!(next(End::Refused(2)), LateKeyNext::Refused(2));
    for (transient, expected) in [
        (true, LateKeyNext::Again(3)),
        (false, LateKeyNext::Unavailable(3)),
    ] {
        let error = 3;
        assert_eq!(next(End::Driver { transient, error }), expected);
    }
    assert_eq!(sent(CommitResolution::Committed), LateKeyNext::Settled);
    assert_eq!(sent(CommitResolution::Retry(3)), LateKeyNext::Again(3));
    assert_eq!(
        sent(CommitResolution::Failed(3)),
        LateKeyNext::Unavailable(3)
    );
    assert_eq!(
        sent(CommitResolution::Unknown(3)),
        LateKeyNext::Read {
            error: 3,
            issuance: 1
        }
    );
}

#[test]
fn transient_late_key_retries_stop_at_the_transaction_limit() {
    assert_eq!(late_key_retry(0, 5), Some(1));
    assert_eq!(late_key_retry(3, 5), Some(4));
    assert_eq!(late_key_retry(4, 5), None);
    assert_eq!(late_key_retry(0, 1), None);
    assert_eq!(late_key_retry(usize::MAX, usize::MAX), None);
}

#[test]
fn late_key_fallback_preserves_the_original_error() {
    assert_eq!(
        late_key_fallback(true, "handoff error"),
        Ok("handoff error")
    );
    assert_eq!(
        late_key_fallback(false, "handoff error"),
        Err("handoff error")
    );
}

#[test]
fn late_key_stage_queues_only_after_one_issuance_write() {
    use LateKeyStage::{Queue, Refuse, Staged};
    for matched in [0, 2] {
        for queued in [None, Some(false), Some(true)] {
            assert_eq!(late_key_stage(matched, queued), Refuse);
        }
    }
    assert_eq!(late_key_stage(1, None), Queue);
    assert_eq!(late_key_stage(1, Some(false)), Refuse);
    assert_eq!(late_key_stage(1, Some(true)), Staged);
}

#[test]
fn only_the_next_check_of_an_issuance_may_move() {
    let grant = IssuedGrant {
        grant: b"grant",
        scope: b"scope",
        granted_at_ms: 9,
        token_generation: Some(4),
    };
    let expected = IssuanceCustody {
        operation: "mint",
        sandbox: "sbx_one",
        owner: "owner",
        generation: 7,
        request: Some(("provider", "digest")),
        authority: Some(grant),
        holder: "held",
        fence: 5,
        created_at: "2027-01-02T00:00:00Z",
        state: LateMintState::Unknown,
    };
    assert!(rejected_issuance_matches(expected, expected));
    for changed in [
        IssuanceCustody {
            operation: "other",
            ..expected
        },
        IssuanceCustody {
            sandbox: "sbx_two",
            ..expected
        },
        IssuanceCustody {
            owner: "other",
            ..expected
        },
        IssuanceCustody {
            generation: 8,
            ..expected
        },
        IssuanceCustody {
            request: None,
            ..expected
        },
        IssuanceCustody {
            request: Some(("another", "digest")),
            ..expected
        },
        IssuanceCustody {
            request: Some(("provider", "another")),
            ..expected
        },
        IssuanceCustody {
            authority: None,
            ..expected
        },
        IssuanceCustody {
            holder: "other",
            ..expected
        },
        IssuanceCustody {
            fence: 6,
            ..expected
        },
        IssuanceCustody {
            created_at: "2027-01-02T00:00:01Z",
            ..expected
        },
        IssuanceCustody {
            state: LateMintState::Accepted,
            ..expected
        },
    ] {
        assert!(!rejected_issuance_matches(changed, expected));
        assert!(!rejected_issuance_matches(expected, changed));
    }
    for authority in [
        IssuedGrant {
            grant: b"other",
            ..grant
        },
        IssuedGrant {
            scope: b"other",
            ..grant
        },
        IssuedGrant {
            granted_at_ms: 8,
            ..grant
        },
        IssuedGrant {
            token_generation: None,
            ..grant
        },
    ] {
        let changed = IssuanceCustody {
            authority: Some(authority),
            ..expected
        };
        assert!(!rejected_issuance_matches(changed, expected));
        assert!(!rejected_issuance_matches(expected, changed));
    }
}
