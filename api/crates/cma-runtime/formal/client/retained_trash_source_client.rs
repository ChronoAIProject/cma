use cma_runtime::admission::JournalStatus;
use cma_runtime::retained_trash_source::*;
use vstd::prelude::*;

verus! {
    pub fn check_historical_removal() {
        let exact = historical_removal_matches(
            HistoricalRemoval {
                operation: b"operation", workspace: b"w", kind: b"remove",
                status: JournalStatus::Completed, sandbox: b"s",
            }, (b"operation", b"w", b"s"),
        );
        let started = historical_removal_matches(
            HistoricalRemoval {
                operation: b"operation", workspace: b"w", kind: b"remove",
                status: JournalStatus::Started, sandbox: b"s",
            }, (b"operation", b"w", b"s"),
        );
        assert(exact && !started); // checks historical_removal_rule with retained_trash_source_client::check_historical_removal in retained_trash_source::historical_removal_contract
    }

    pub fn check_indexed_trash_source() {
        let removal = indexed_trash_source(b"remove_workspace", Some("completed"), Some("workspace"), None);
        let refused = indexed_trash_source(b"remove_workspace", Some("failed"), Some("workspace"), None);
        assert(removal == IndexedTrashSource::RemovedWorkspace && refused == IndexedTrashSource::Unqualified); // checks indexed_trash_source_rule with retained_trash_source_client::check_indexed_trash_source in retained_trash_source::indexed_source_contract
    }

    pub fn check_retained_workspace_marker() {
        let exact = retained_workspace_marker(Some("w"), "w");
        let absent = retained_workspace_marker(None, "w");
        assert(exact && !absent); // checks retained_workspace_marker_rule with retained_trash_source_client::check_retained_workspace_marker in retained_trash_source::indexed_source_contract
    }

    pub fn check_indexed_workspace_removal() {
        let exact = indexed_workspace_removal_matches((b"op", "w"), b"op", Some("w"), Some("w"));
        let absent = indexed_workspace_removal_matches((b"op", "w"), b"op", Some("w"), None);
        assert(exact && !absent); // checks indexed_workspace_removal_rule with retained_trash_source_client::check_indexed_workspace_removal in retained_trash_source::indexed_source_contract
    }

    pub fn check_indexed_workspace_discard() {
        let exact = indexed_workspace_discard_matches(Some("w"), Some("w"));
        let absent = indexed_workspace_discard_matches(None, None);
        assert(exact && !absent); // checks indexed_workspace_discard_rule with retained_trash_source_client::check_indexed_workspace_discard in retained_trash_source::indexed_source_contract
    }

    pub fn check_indexed_slot_purge() {
        let exact = indexed_slot_purge_matches((b"op", "slot"), b"op", Some("slot"));
        let absent = indexed_slot_purge_matches((b"op", "slot"), b"op", None);
        assert(exact && !absent); // checks indexed_slot_purge_rule with retained_trash_source_client::check_indexed_slot_purge in retained_trash_source::indexed_source_contract
    }

    pub fn check_retained_workspace_publication() {
        let bootstrap = retained_workspace_publication(b"bootstrap", Some("completed"));
        let failed = retained_workspace_publication(b"bootstrap", Some("failed"));
        assert(bootstrap == WorkspacePublication::Bootstrap && failed == WorkspacePublication::Ignore); // checks retained_workspace_publication_rule with retained_trash_source_client::check_retained_workspace_publication in retained_trash_source::historical_removal_contract
    }

    pub fn check_retained_workspace_path_candidate() {
        let single = [119u8];
        let name: &[u8] = &single;
        let empty: &[u8] = b"";
        assert(name@.len() == 1 && name@[0] == 119 && empty@.len() == 0);
        assert forall|i: int| 0 <= i < name@.len() implies #[trigger] name@[i] == 119 by {}
        let accepted = retained_workspace_path_candidate(name, name, name);
        let wrong = retained_workspace_path_candidate(name, empty, name);
        assert(accepted && !wrong); // checks retained_workspace_path_candidate_rule with retained_trash_source_client::check_retained_workspace_path_candidate in retained_trash_source::historical_removal_contract
    }

    pub fn check_retained_source_digest() {
        let digest: &[u8] = b"digest";
        let wrong: &[u8] = b"";
        assert(digest@.len() == 6 && wrong@.len() == 0);
        let accepted = retained_source_digest_matches(digest, digest);
        let refused = retained_source_digest_matches(digest, wrong);
        assert(accepted && !refused); // checks retained_source_digest_rule with retained_trash_source_client::check_retained_source_digest in retained_trash_source::historical_removal_contract
    }
}
