use cma_usage::budget::{
    parent_view_rules::stored_parent_view_is_valid, stored_parent_rules::ParentKey,
};

#[test]
fn stored_parent_checks_only_the_selected_certification() {
    let key = ParentKey {
        agent: "agt",
        turn: 7,
    };
    let stored = Some("turn:agt:7");
    assert!(!stored_parent_view_is_valid(
        &key,
        Some("turn:agt:07"),
        (None, None),
        || panic!("a foreign key must be refused before policy validation"),
        None::<&u8>,
        |_| unreachable!(),
        || unreachable!(),
    ));
    assert!(!stored_parent_view_is_valid(
        &key,
        stored,
        (None, None),
        || true,
        None::<&u8>,
        |_| unreachable!(),
        || true,
    ));
    assert!(stored_parent_view_is_valid(
        &key,
        stored,
        (None, None),
        || true,
        Some(&17),
        |proof| *proof == 17,
        || panic!("a decoded certificate does not inspect the raw field"),
    ));
}
