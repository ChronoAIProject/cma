//! What a stored prefix of a legacy log proves, and when the history and the checkpoint of its Agent are asked.
use cma_core_store::agent_log_storage::legacy_proof::rules::{
    prefix_admission, zero_digest, PrefixAdmission, PrefixLimits, StoredPrefix,
};
use std::cell::Cell;
use PrefixAdmission::{Ahead, Corrupt, Current, Stale};

const OWN: [u8; 2] = [5, 6];

fn stored(head: u64) -> StoredPrefix<'static> {
    StoredPrefix {
        head,
        entries: head,
        bytes: if head == 0 { 0 } else { 9 },
        through: head,
        history: &OWN,
        head_hash: if head == 0 { &[0, 0] } else { &[0, 1] },
    }
}

/// Judge a prefix, and report which questions about its Agent were asked.
fn admitted(
    prefix: StoredPrefix<'_>,
    revision: u64,
    captured: (u64, u64),
    checkpoint: (bool, bool),
) -> (PrefixAdmission, &'static str) {
    let (valid, agrees) = checkpoint;
    let limits = PrefixLimits {
        entries: 8,
        bytes: 90,
    };
    let asked = Cell::new("nothing");
    let history = || {
        assert_eq!(asked.replace("history"), "nothing");
        OWN
    };
    let admission = prefix_admission(prefix, history, revision, captured, limits, valid, || {
        assert_eq!(asked.replace("history, then checkpoint"), "history");
        agrees
    });
    (admission, asked.get())
}

#[test]
fn an_empty_log_has_the_zero_digest() {
    assert!(zero_digest(&[0; 32]) && zero_digest(&[]));
    let mut last = [0; 32];
    last[31] = 1;
    assert!(!zero_digest(&last) && !zero_digest(&[1, 0]));
}

#[test]
fn a_stored_prefix_is_current_only_for_its_own_agent() {
    const BOTH: &str = "history, then checkpoint";
    let now = (4, 2);
    for (checkpoint, expected) in [
        ((true, true), (Current, BOTH)),
        ((true, false), (Corrupt, BOTH)),
        ((false, false), (Current, "history")),
        ((false, true), (Current, "history")),
    ] {
        assert_eq!(admitted(stored(4), 2, now, checkpoint), expected);
    }
    // An older proof is never compared, whether its head or its revision is older.
    for captured in [(5, 2), (4, 3), (5, 3)] {
        let judged = admitted(stored(4), 2, captured, (true, false));
        assert_eq!(judged, (Stale, "history"));
    }
    // A proof ahead of its Agent is refused first, also with a wrong shape.
    for (head, revision) in [(5, 2), (4, 3), (5, 1)] {
        for history in [&OWN[..], &[7]] {
            let mut prefix = stored(head);
            prefix.history = history;
            let judged = admitted(prefix, revision, now, (true, true));
            assert_eq!(judged, (Ahead, "nothing"));
        }
    }
}

#[test]
fn a_wrong_shape_is_damage_for_a_current_and_an_older_proof() {
    let changes: [(&str, fn(&mut StoredPrefix<'_>)); 7] = [
        ("history", |prefix| prefix.history = &[5, 7]),
        ("shorter history", |prefix| prefix.history = &[5]),
        ("entries", |prefix| prefix.entries = 3),
        ("checkpoint position", |prefix| prefix.through = 3),
        ("size", |prefix| prefix.bytes = 91),
        ("empty log with bytes", |prefix| {
            *prefix = stored(0);
            prefix.bytes = 1;
        }),
        ("empty log with a digest", |prefix| {
            *prefix = stored(0);
            prefix.head_hash = &[0, 1];
        }),
    ];
    for (name, change) in changes {
        for captured in [(4, 2), (5, 3)] {
            let mut prefix = stored(4);
            change(&mut prefix);
            let judged = admitted(prefix, 2, captured, (true, true));
            assert_eq!(judged, (Corrupt, "history"), "{name}");
        }
    }
    let empty = admitted(stored(0), 2, (0, 2), (true, true));
    assert_eq!(empty, (Current, "history, then checkpoint"));
    let full = admitted(stored(9), 2, (9, 2), (true, true));
    assert_eq!(full, (Corrupt, "history"));
}
