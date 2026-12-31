use cma_runtime::skill_publication::*;

#[test]
fn skill_publication_boundaries() {
    assert!(published_receipt(Some(("o","r","a","s","h")), ("o","r","a","s","h")));
    assert!(!published_receipt(Some(("o","r","a","s","H")), ("o","r","a","s","h")));
    let expected = ("o", "r", "a", "s", "h");
    assert!(!published_receipt(None, expected));
    assert!(!published_receipt(Some(("x", "r", "a", "s", "h")), expected));
    assert!(!published_receipt(Some(("o", "x", "a", "s", "h")), expected));
    assert!(!published_receipt(Some(("o", "r", "x", "s", "h")), expected));
    assert!(!published_receipt(Some(("o", "r", "a", "x", "h")), expected));
    assert!(!archive_member(Some(Some("x")), Some("y")));
    assert!(!archive_member(Some(None), Some("")));
    assert!(!archive_member(Some(Some("")), None));
    assert!(!proof_optional(false, None));
    assert!(!discard_previous(false, None));
    assert!(!retry_budget(true, Some(false)));
    assert!(!terminal_evidence(Some(true)));
    assert!(proof_optional(true, None));
    assert!(!proof_optional(true, Some((1,2))));
    assert!(replay_authorized(false, true));
    assert!(!replay_authorized(false, false));
    assert!(reservation_needed(Some("c"), true));
    assert!(!reservation_needed(Some("c"), false));
    assert!(terminal_evidence(Some(false)));
    assert!(!terminal_evidence(None));
    assert!(previous_unavailable("skill_unavailable"));
    assert!(!previous_unavailable("skill_unavailable_now"));
    assert!(retry_budget(true, Some(true)));
    assert!(!retry_budget(false, Some(true)));
    assert!(discard_previous(false, Some((1,2))));
    assert!(!discard_previous(true, Some((1,2))));
    assert!(archive_member(Some(None), None));
    assert!(!archive_member(None, None));
    assert!(retain_extras(3, 2));
    assert!(!retain_extras(2, 2));
    assert!(comparison_path(4096, 64));
    assert!(!comparison_path(1, 65));
    assert!(root_marker(0, "m", "m"));
    assert!(!root_marker(1, "m", "m"));
    assert!(file_unchanged((1,2,3,4,5), (1,2,3,4,5)));
    assert!(!file_unchanged((1,2,3,4,5), (1,2,3,4,6)));
}
