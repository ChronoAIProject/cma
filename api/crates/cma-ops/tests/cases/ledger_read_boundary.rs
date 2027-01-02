use cma_ops::ledger_read_rules::{
    ledger_charge_bytes, ledger_cursor, ledger_digest_frame, ledger_digest_start, ledger_lookup,
    ledger_next_dependency, ledger_read_result, ledger_select_row, LedgerByteCharge, LedgerLookup,
    LedgerQuery,
};

#[test]
fn ledger_lookup_preserves_both_physical_layouts() {
    fn keys<'a>(query: LedgerQuery<'a>, suffix: Option<&str>) -> Vec<(&'static str, &'a str)> {
        assert_eq!((query.sort_key, query.ascending), ("_id", 1));
        assert_eq!(query.index_suffix, suffix);
        let mut fields = vec![(query.id.key, query.id.value)];
        if let Some(name) = query.name {
            fields.push((name.key, name.value));
        }
        fields
    }

    let direct = ledger_lookup(LedgerLookup::Id {
        collection: "sandboxes",
        id: "sbx-1",
    });
    assert_eq!(direct.current.collection, "sandboxes");
    assert_eq!(keys(direct.current, None), [("_id", "sbx-1")]);
    assert!(direct.legacy.is_none());

    let workspace = ledger_lookup(LedgerLookup::Workspace {
        sandbox: "sbx-1",
        name: "main workspace",
    });
    let old_workspace = workspace.legacy.unwrap();
    assert_eq!(workspace.current.collection, "workspaces");
    assert_eq!(old_workspace.collection, "workspaces");
    assert_eq!(
        keys(workspace.current, Some("_id")),
        [("sandbox_id", "sbx-1"), ("name", "main workspace")]
    );
    assert_eq!(
        keys(old_workspace, Some("_id")),
        [
            ("record.sandbox_id", "sbx-1"),
            ("record.name", "main workspace")
        ]
    );

    let worktree = ledger_lookup(LedgerLookup::Worktree {
        workspace: "ws-2",
        name: "checkout",
    });
    let old_worktree = worktree.legacy.unwrap();
    assert_eq!(worktree.current.collection, "worktrees");
    assert_eq!(old_worktree.collection, "worktrees");
    assert_eq!(
        keys(worktree.current, None),
        [("workspace_id", "ws-2"), ("name", "checkout")]
    );
    assert_eq!(
        keys(old_worktree, Some("_id")),
        [("record.workspace_id", "ws-2"), ("record.name", "checkout")]
    );

    let agents = ledger_lookup(LedgerLookup::Agents { worktree: "wt-3" });
    let old_agents = agents.legacy.unwrap();
    assert_eq!(agents.current.collection, "agents");
    assert_eq!(old_agents.collection, "agents");
    assert_eq!(keys(agents.current, Some("_id")), [("worktree_id", "wt-3")]);
    assert_eq!(keys(old_agents, Some("_id")), [("record.worktree_id", "wt-3")]);
}

#[test]
fn ledger_limits_preserve_the_one_row_overrun_witness() {
    let first = ledger_cursor(0, 256).unwrap();
    assert_eq!((first.limit, first.max_seconds), (257, 2));
    assert_eq!(ledger_cursor(256, 256).unwrap().limit, 1);
    assert!(ledger_cursor(257, 256).is_none());
    assert_eq!(ledger_next_dependency(255, 256), Some(256));
    assert_eq!(ledger_next_dependency(256, 256), None);
    assert_eq!(ledger_next_dependency(257, 256), None);

    assert!(matches!(
        ledger_charge_bytes(10, 2, 12),
        LedgerByteCharge::Charged(12)
    ));
    assert!(matches!(
        ledger_charge_bytes(10, 3, 12),
        LedgerByteCharge::OverLimit(13)
    ));
    assert!(matches!(
        ledger_charge_bytes(usize::MAX, 1, usize::MAX),
        LedgerByteCharge::Overflow
    ));
}

#[test]
fn ledger_selects_only_uncontested_evidence() {
    assert_eq!(ledger_select_row(Some("first"), None), Some("first"));
    assert_eq!(ledger_select_row(Some("first"), Some("conflict")), None);
    assert_eq!(ledger_select_row(None::<&str>, None), None);
}

#[test]
fn ledger_digest_preserves_the_input_order_and_lengths() {
    let initial = ledger_digest_start(b"fingerprint");
    assert_eq!(
        initial[0],
        b"chrono.runtime.ledger.collection.authority.v1\0"
    );
    assert_eq!(initial[1], b"fingerprint");
    let frame = ledger_digest_frame(b"index:agents", b"\x05\x00\x00\x00\x00");
    assert_eq!(frame[0], (12, b"index:agents".as_slice()));
    assert_eq!(frame[1], (5, b"\x05\x00\x00\x00\x00".as_slice()));
}

#[test]
fn ledger_observation_preserves_digest_and_counter_order() {
    assert_eq!(ledger_read_result("observed", 3, 19), ("observed", 3, 19));
    assert_eq!(ledger_read_result("empty", 0, 0), ("empty", 0, 0));
}
