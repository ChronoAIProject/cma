use cma_core_store::agent_command_worker_store::{
    check_command_id_scan,
    scan_rules::{inside_frontier, listed_page, scan_cursor_goes_on, scan_frontier, Frontier},
};
use layer2_core::{
    sandbox::{
        agent_io::CommandLedgerError,
        store::{Page, PageRequest},
    },
    AgentCommandId,
};

#[test]
fn a_scan_only_goes_forward() {
    for (cursor, last, next, forward) in [
        (Some("acmd_1"), Some("acmd_2"), None, true),
        (Some("acmd_1"), Some("acmd_2"), Some("acmd_2"), true),
        (Some("acmd_1"), Some("acmd_2"), Some("acmd_3"), true),
        (Some("acmd_1"), None, Some("acmd_2"), true),
        (None, None, Some("acmd_1"), true),
        (None, None, Some(""), false),
        (Some("acmd_1"), None, Some("acmd_1"), false),
        (Some("acmd_2"), None, Some("acmd_1"), false),
        (None, Some("acmd_2"), Some("acmd_1"), false),
    ] {
        assert_eq!(scan_cursor_goes_on(cursor, last, next), forward);
    }
}

#[test]
fn only_a_full_list_goes_on() {
    for (limit, rows, last, next, exact) in [
        (2, 0, None, None, true),
        (2, 2, Some("b"), None, true),
        (2, 2, Some("b"), Some("b"), true),
        (2, 3, Some("c"), None, false),
        (2, 3, Some("c"), Some("c"), false),
        (2, 1, Some("a"), Some("a"), false),
        (2, 2, Some("b"), Some("a"), false),
        (0, 0, None, Some("a"), false),
    ] {
        assert_eq!(listed_page(limit, rows, last, next), exact);
    }
}

#[test]
fn the_scan_behind_sets_the_frontier() {
    assert_eq!(scan_frontier(None, None), Frontier::Open);
    assert_eq!(scan_frontier(Some("a"), None), Frontier::First);
    assert_eq!(scan_frontier(None, Some("a")), Frontier::Second);
    assert_eq!(scan_frontier(Some("a"), Some("a")), Frontier::First);
    for (earlier, later) in [("a", "b"), ("acmd_1", "acmd_10"), ("z", "ä"), ("", "a")] {
        assert_eq!(scan_frontier(Some(earlier), Some(later)), Frontier::First);
        assert_eq!(scan_frontier(Some(later), Some(earlier)), Frontier::Second);
    }
}

#[test]
fn a_row_counts_up_to_the_frontier() {
    assert!(inside_frontier("b", None));
    assert!(inside_frontier("b", Some("b")));
    assert!(inside_frontier("a", Some("b")));
    assert!(!inside_frontier("b", Some("a")));
}

#[test]
fn a_list_of_ids_is_ordered_after_its_cursor() {
    let ids = [1, 2, 3].map(|n| AgentCommandId::parse(format!("acmd_{n:032}")).unwrap());
    let check = |cursor: Option<&AgentCommandId>, items: &[&AgentCommandId], next| {
        let page = PageRequest::new(2, cursor.map(|id| id.to_string())).unwrap();
        let items: Vec<_> = items.iter().map(|id| (*id).clone()).collect();
        check_command_id_scan(&page, &Page { items, next })
    };
    let [a, b, c] = &ids;
    assert_eq!(check(None, &[a, b], None), Ok(()));
    assert_eq!(check(Some(a), &[b, c], Some(c.to_string())), Ok(()));
    for (cursor, items) in [
        (Some(a), vec![a, b]),
        (None, vec![b, a]),
        (None, vec![a, a]),
        (None, vec![a, b, c]),
    ] {
        let answer = check(cursor, &items, None);
        assert_eq!(answer, Err(CommandLedgerError::Corrupt));
    }
}
