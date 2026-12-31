use crate::enforcement::{matches_at, same_bytes};
use crate::filesystem_rules::path_window;
use vstd::prelude::*;

verus! {
    pub open spec fn workspace_journal_lower_hex(byte: u8) -> bool {
        b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
    }

    pub open spec fn workspace_journal_name_byte(byte: u8) -> bool {
        workspace_journal_lower_hex(byte) || b'g' <= byte <= b'z' || b'A' <= byte <= b'Z'
            || byte == b'.' || byte == b'-'
    }

    pub open spec fn canonical_workspace_journal_name_rule(name: Seq<u8>, result: bool) -> bool {
        result <==> name.len() == 69 && matches_at(name, b".json"@, 64)
            && (forall|i: int| 0 <= i < 64 ==> workspace_journal_lower_hex(#[trigger] name[i]))
    }

    pub open spec fn temporary_workspace_journal_name_rule(name: Seq<u8>, result: bool) -> bool {
        result <==> name.len() <= 240
            && matches_at(name, b".workspace-journal-"@, 0)
            && matches_at(name, b".tmp"@, name.len() - 4)
            && (forall|i: int| 0 <= i < name.len() ==> workspace_journal_name_byte(#[trigger] name[i]))
    }

    pub open spec fn workspace_journal_name_rule(name: Seq<u8>, result: Option<WorkspaceJournalFile>) -> bool {
        let canonical = canonical_workspace_journal_name_rule(name, true);
        let temporary = temporary_workspace_journal_name_rule(name, true);
        &&& (result == Some(WorkspaceJournalFile::Canonical) <==> canonical)
        &&& (result == Some(WorkspaceJournalFile::Temporary) <==> !canonical && temporary)
        &&& (result.is_none() <==> !canonical && !temporary)
    }

    pub open spec fn workspace_journal_entry_bound_rule(index: usize, result: bool) -> bool {
        result <==> index + 1 != 1025
    }

    pub open spec fn workspace_journal_bytes_rule(size: u64, result: bool) -> bool {
        result <==> size <= 8388608
    }

    pub open spec fn workspace_journal_file_rule(regular: bool, size: u64, result: bool) -> bool {
        result <==> regular && size <= 8388608
    }

    pub open spec fn workspace_journal_path_rule(observed: Seq<PathPart>, expected: Seq<PathPart>, result: bool) -> bool {
        result <==> observed.len() == expected.len()
            && path_window(observed, 0, expected, 0, observed.len() as int)
    }

    pub open spec fn shared_move_source_rule(relative: Seq<PathPart>, result: bool) -> bool {
        let blocked = relative.len() > 0 && match relative[0] {
            PathPart::Normal(name) => same_bytes(name@, b".trash"@),
            _ => false,
        };
        result <==> !blocked
    }

    pub open spec fn shared_move_recovery_rule(private_present: bool, result: SharedMoveRecovery) -> bool {
        (result == SharedMoveRecovery::Publish) == private_present
    }

    pub open spec fn workspace_journal_directory_rule(directory: bool, symlink: bool, result: bool) -> bool {
        result <==> directory && !symlink
    }

    pub open spec fn workspace_journal_path_parts_rule<P, N>(parent: Option<P>, name: Option<N>, result: WorkspaceJournalPathParts<P, N>) -> bool {
        &&& (result is MissingParent <==> parent.is_none())
        &&& (result is InvalidStem <==> parent.is_some() && name.is_none())
        &&& match result {
            WorkspaceJournalPathParts::Ready(actual_parent, actual_stem) =>
                parent == Some(actual_parent) && name == Some(actual_stem),
            _ => true,
        }
    }

    pub open spec fn shared_move_private_rule(retained: u64, observed: u64, workspace: Option<&[u8]>, result: SharedMovePrivate) -> bool {
        &&& (result is Refuse <==> retained != observed)
        &&& (result is Publish <==> retained == observed && workspace.is_none())
        &&& (result is RequireMarker <==> retained == observed && workspace.is_some())
        &&& match result {
            SharedMovePrivate::RequireMarker(required) => required@ == workspace.unwrap()@,
            _ => true,
        }
    }

    pub open spec fn shared_move_marker_rule(expected: Seq<u8>, observed: Option<&[u8]>, result: bool) -> bool {
        result <==> observed.is_some() && same_bytes(expected, observed.unwrap()@)
    }

    pub open spec fn shared_move_live_inode_rule(observed: u64, retained: u64, result: bool) -> bool {
        result <==> observed == retained
    }

    pub open spec fn shared_move_live_device_rule(observed: u64, home: u64, result: bool) -> bool {
        result <==> observed == home
    }
}
