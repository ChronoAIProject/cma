use cma_core_store::conversation_mutation_validation::rules::*;

#[test]
fn append_advances_exact_coordinates_and_preserves_overflow_precedence() {
    assert_eq!(
        advance(
            Cursor {
                revision: 6,
                last: 11
            },
            Some(3)
        ),
        Advance::Candidate(Cursor {
            revision: 7,
            last: 14
        })
    );
    let full = Cursor {
        revision: u64::MAX,
        last: u64::MAX,
    };
    assert_eq!(advance(full, None), Advance::SequenceConflict);
    assert_eq!(advance(full, Some(1)), Advance::RevisionConflict);
    assert_eq!(
        advance(
            Cursor {
                revision: 6,
                ..full
            },
            Some(1)
        ),
        Advance::SequenceConflict
    );
}

#[test]
fn append_needs_the_exact_live_conversation_observation() {
    let current = Cursor {
        revision: 4,
        last: 6,
    };
    let next = Cursor {
        revision: 5,
        last: 8,
    };
    let compare = |actual_last, live, same_conversation| {
        observed(
            Input {
                time_valid: true,
                generation: 7,
                events_present: true,
                same_conversation,
            },
            Observed {
                cursor: current,
                actual_last,
                live,
            },
            Replacement {
                cursor: next,
                live: true,
            },
            current,
            next,
        )
    };
    assert!(compare(6, true, true));
    assert!(!compare(7, true, true));
    assert!(!compare(6, false, true));
    assert!(!compare(6, true, false));
}

#[test]
fn both_heads_must_keep_the_requested_runtime_generation() {
    assert!(generation(5, Some(5), Some(5)));
    assert!(!generation(5, Some(5), Some(6)));
    assert!(!generation(5, Some(4), Some(5)));
    assert!(!generation(5, None, Some(5)));
}

#[test]
fn append_cannot_change_its_owner_or_ancestry() {
    let saved = Lineage {
        agent: "agt",
        worktree: "tree",
        workspace: "space",
        sandbox: "box",
        owner: "owner",
        creation_identity: "key",
        creation_fingerprint: "creation",
    };
    assert!(lineage(CurrentLineage(saved), ReplacementLineage(saved)));
    for changed in [
        Lineage {
            owner: "foreign",
            ..saved
        },
        Lineage {
            workspace: "other",
            ..saved
        },
        Lineage {
            sandbox: "other",
            ..saved
        },
        Lineage {
            creation_identity: "other",
            ..saved
        },
    ] {
        assert!(!lineage(CurrentLineage(saved), ReplacementLineage(changed)));
    }
}
