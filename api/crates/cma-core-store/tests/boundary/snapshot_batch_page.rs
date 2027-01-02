use cma_core_store::{
    snapshot_batch_page::rules::{
        children_are_read, inventory_has_next, inventory_window, joined_value, lineage_matches,
        page_envelope, page_slot, union_batch_size, uses_bson_size_fallback, InventoryPageWindow,
        JoinedField, PageEnvelope,
    },
    snapshot_batched_children::rules::ChildEnvelope,
};

#[test]
fn joined_hierarchy_page_keeps_bounds_and_fallback() {
    assert!(!children_are_read(0));
    assert!(children_are_read(1));
    assert_eq!(page_envelope("sandbox"), PageEnvelope::Sandbox);
    assert_eq!(
        page_envelope("oversized"),
        PageEnvelope::Child(ChildEnvelope::Oversized)
    );
    assert_eq!(
        page_envelope("Sandbox"),
        PageEnvelope::Child(ChildEnvelope::Unknown)
    );
    assert_eq!(union_batch_size(200), Some(3_264));
    assert_eq!(union_batch_size(268_435_451), Some(4_294_967_280));
    assert_eq!(union_batch_size(268_435_452), None);
    assert_eq!(inventory_window(0, 200), None);
    assert_eq!(inventory_window(201, 200), None);
    assert_eq!(
        inventory_window(200, 200),
        Some(InventoryPageWindow {
            query_limit: 201,
            cursor_batch: 202
        })
    );
    assert!(!inventory_has_next(200, 200));
    assert!(inventory_has_next(201, 200));
    assert!(!uses_bson_size_fallback(None));
    assert!(!uses_bson_size_fallback(Some(10335)));
    for code in [4568, 10334, 17419] {
        assert!(uses_bson_size_fallback(Some(code)));
    }
}

#[test]
fn a_page_refuses_odd_lists_and_keeps_absent_parents() {
    assert_eq!(joined_value(JoinedField::Found(7)), Some(7));
    assert_eq!(joined_value(JoinedField::<u8>::Missing), None);
    assert_eq!(joined_value(JoinedField::<u8>::OtherType), None);

    let (workspaces, agents) = ([1_u16, 2], [9_u32]);
    let orphans = page_slot::<u8, _, u64, _>(None, Some(&workspaces), None, Some(&agents));
    assert!(orphans.is_none());
    let slot = page_slot::<_, _, u64, _>(Some(&3_u8), Some(&workspaces), None, Some(&agents));
    let slot = slot.unwrap();
    assert_eq!((*slot.sandbox, slot.workspaces), (3, &workspaces[..]));
    assert!(slot.worktrees.is_empty());
    assert_eq!(slot.agents, agents);
}

#[test]
fn a_child_row_names_its_own_parents_and_owner() {
    let workspace = ["wks", "sbx", "owner"];
    let worktree = ["wkt", "wks", "sbx", "owner"];
    assert!(lineage_matches(workspace, workspace.map(Some), 5, Some(5)));
    assert!(lineage_matches(worktree, worktree.map(Some), 5, Some(5)));
    for column in 0..worktree.len() {
        for stored in [None, Some("other")] {
            let mut row = worktree.map(Some);
            row[column] = stored;
            assert!(!lineage_matches(worktree, row, 5, Some(5)), "{column}");
        }
    }
    for revision in [None, Some(4), Some(6), Some(-5)] {
        assert!(!lineage_matches(
            workspace,
            workspace.map(Some),
            5,
            revision
        ));
    }
}
