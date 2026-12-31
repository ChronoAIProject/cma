use cma_runtime::skill_preparation::*;

#[test]
fn skill_preparation_boundaries() {
    assert!(attempt_readable(false, 5, 5));
    assert!(!attempt_readable(true, 2, 5));
    assert!(attempt_complete(b"abc", b"abc"));
    assert!(!attempt_complete(b"ab", b"abc"));
    assert!(interrupted_write(b"ab", b"abc"));
    assert!(!interrupted_write(b"abc", b"abc"));
    assert!(attempt_available(4, 5));
    assert!(!attempt_available(5, 5));
    assert!(search_fits(usize::MAX - 1, 1));
    assert!(!search_fits(usize::MAX, 1));
    assert!(allocation_matches(b"1:3", Some(b"1:3")));
    assert!(!allocation_matches(b"01:3", Some(b"1:3")));
    assert!(proof_file(true, false, 4096));
    assert!(!proof_file(true, false, 4097));
    assert!(proof_request("a", "a"));
    assert!(!proof_request("a", "A"));
    assert!(proof_digest(b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"));
    let mut changed = [b'a'; 64];
    changed[63] = b'F';
    assert!(!proof_digest(&changed));
    assert!(!proof_digest(&changed[..63]));
    assert!(interrupted_write(b"", b"abc"));
    assert!(!interrupted_write(b"ac", b"abc"));
    assert!(!attempt_readable(false, 0, 5));
    assert!(!attempt_readable(false, 6, 5));
    assert!(!allocation_matches(b"1:2", Some(b"1:3")));
    assert!(!allocation_matches(b"", None));
    assert!(!isolation_binding("x", "x", None, "d", "e"));
    assert!(isolation_binding("x", "x", None, "d", "d"));
    assert!(legacy_evidence(false, false, false, false));
    assert!(!legacy_evidence(false, false, false, true));
    assert!(recoverable_attempt(1, false));
    assert!(!recoverable_attempt(1, true));
    assert!(published_tree(false, true));
    assert!(!published_tree(false, false));
    assert!(tree_evidence(Some("a"), "a"));
    assert!(!tree_evidence(None, ""));
    assert!(isolation_binding("x-1", "x", Some("x-1"), "d", "d"));
    assert!(!isolation_binding("x-01", "x", Some("x-1"), "d", "d"));
    assert!(isolation_retired(true, true));
    assert!(!isolation_retired(true, false));
}
