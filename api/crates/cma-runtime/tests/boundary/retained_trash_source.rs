use cma_runtime::admission::JournalStatus;
use cma_runtime::retained_trash_source::*;

#[test]
fn historical_removal_contract() {
    let record = || HistoricalRemoval {
        operation: b"op",
        workspace: b"w",
        kind: b"remove",
        status: JournalStatus::Completed,
        sandbox: b"s",
    };
    let requested = (b"op".as_slice(), b"w".as_slice(), b"s".as_slice());
    assert!(historical_removal_matches(record(), requested));
    assert!(!historical_removal_matches(
        HistoricalRemoval {
            status: JournalStatus::Started,
            ..record()
        },
        requested
    ));
    assert!(!historical_removal_matches(
        HistoricalRemoval {
            kind: b"prepare",
            ..record()
        },
        requested
    ));
    assert!(!historical_removal_matches(
        record(),
        (b"other", b"w", b"s")
    ));
    assert!(!historical_removal_matches(
        record(),
        (b"op", b"other", b"s")
    ));
    assert!(!historical_removal_matches(
        record(),
        (b"op", b"w", b"other")
    ));
    assert_eq!(
        retained_workspace_publication(b"bootstrap", Some("completed")),
        WorkspacePublication::Bootstrap
    );
    assert_eq!(
        retained_workspace_publication(b"initialize_workspace", Some("completed")),
        WorkspacePublication::Initialize
    );
    assert_eq!(
        retained_workspace_publication(b"bootstrap", Some("failed")),
        WorkspacePublication::Ignore
    );
    assert_eq!(
        retained_workspace_publication(b"purge_agent_slot", Some("completed")),
        WorkspacePublication::Ignore
    );
    assert!(retained_workspace_path_candidate(b"w", b"w", b"project"));
    assert!(!retained_workspace_path_candidate(b"w", b"w", b".."));
    assert!(!retained_workspace_path_candidate(
        b"relative",
        b"other",
        b"project"
    ));
    assert!(retained_source_digest_matches(b"abc", b"abc"));
    assert!(!retained_source_digest_matches(b"abc", b"ABC"));
}

#[test]
fn indexed_source_contract() {
    use IndexedTrashSource::*;
    assert_eq!(
        indexed_trash_source(
            b"remove_workspace",
            Some("completed"),
            Some("workspace"),
            None
        ),
        RemovedWorkspace
    );
    assert_eq!(
        indexed_trash_source(
            b"remove_workspace",
            Some("completed"),
            Some("agent_slot"),
            None
        ),
        Unqualified
    );
    assert_eq!(
        indexed_trash_source(
            b"initialize_workspace",
            Some("failed"),
            Some("workspace"),
            Some("workspace_initialize_discarded")
        ),
        DiscardedInitialization
    );
    assert_eq!(
        indexed_trash_source(
            b"initialize_workspace",
            Some("failed"),
            Some("workspace"),
            Some("other")
        ),
        Unqualified
    );
    assert_eq!(
        indexed_trash_source(
            b"purge_agent_slot",
            Some("completed"),
            Some("agent_slot"),
            None
        ),
        PurgedAgentSlot
    );
    assert_eq!(
        indexed_trash_source(
            b"purge_agent_slot",
            Some("failed"),
            Some("agent_slot"),
            None
        ),
        Unqualified
    );
    assert!(retained_workspace_marker(Some("w"), "w"));
    assert!(!retained_workspace_marker(None, "w"));
    assert!(!retained_workspace_marker(Some("other"), "w"));
    assert!(indexed_workspace_removal_matches(
        (b"op", "w"),
        b"op",
        Some("w"),
        Some("w")
    ));
    assert!(!indexed_workspace_removal_matches(
        (b"op", "w"),
        b"op",
        Some("w"),
        None
    ));
    assert!(!indexed_workspace_removal_matches(
        (b"op", "w"),
        b"other",
        Some("w"),
        Some("w")
    ));
    assert!(!indexed_workspace_removal_matches(
        (b"op", "w"),
        b"op",
        Some("other"),
        Some("other")
    ));
    assert!(indexed_workspace_discard_matches(Some("w"), Some("w")));
    assert!(!indexed_workspace_discard_matches(None, None));
    assert!(!indexed_workspace_discard_matches(Some("w"), Some("other")));
    assert!(indexed_slot_purge_matches(
        (b"op", "slot"),
        b"op",
        Some("slot")
    ));
    assert!(!indexed_slot_purge_matches(
        (b"op", "slot"),
        b"other",
        Some("slot")
    ));
    assert!(!indexed_slot_purge_matches(
        (b"op", "slot"),
        b"op",
        Some("other")
    ));
}
