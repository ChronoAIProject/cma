use crate::enforcement::{matches_at, same_bytes};
use crate::filesystem_rules::path_window;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

    pub open spec fn workspace_journal_commit_rule<E>(write: Result<(), E>, result: WorkspaceJournalCommit<E>) -> bool {
        &&& (result is Rename <==> write.is_ok())
        &&& match result {
            WorkspaceJournalCommit::RemoveAndReport(error) => write == Err(error),
            _ => true,
        }
    }

    pub open spec fn workspace_observed_entry_rule<T, E>(
        observation: Result<T, (WorkspaceJournalErrorKind, E)>, result: Result<Option<T>, E>,
    ) -> bool {
        &&& (result == Ok(None) <==> exists |error: E| observation == Err((WorkspaceJournalErrorKind::NotFound, error)))
        &&& (forall |value: T| result == Ok(Some(value)) <==> observation == Ok(value))
        &&& (forall |error: E| result == Err(error) <==> observation == Err((WorkspaceJournalErrorKind::Other, error)))
    }

    pub open spec fn workspace_observed_absence_rule<T, E>(observation: Result<Option<T>, E>, result: bool) -> bool {
        result <==> observation == Ok(None)
    }

    pub open spec fn shared_move_artifact_rule<W>(workspace: Option<W>, result: bool) -> bool {
        result <==> workspace.is_none()
    }
    pub open spec fn workspace_request_identity_rule(
        request: WorkspaceRequestIdentity, record: WorkspaceRequestIdentity, computed: Seq<u8>, result: bool,
    ) -> bool {
        result <==> same_bytes(request.digest@, computed)
            && same_bytes(request.operation@, record.operation@)
            && same_bytes(request.digest@, record.digest@)
            && same_bytes(request.workspace@, record.workspace@)
    }

    pub open spec fn workspace_request_name_rule(name: &[u8], result: bool) -> bool {
        crate::decisions::safe_component_name(name, result)
    }

    pub open spec fn workspace_prepare_depth_rule(depth: u32, result: bool) -> bool {
        result <==> 1 <= depth <= 1_000
    }
    pub open spec fn workspace_prepare_source_rule(
        source: WorkspacePrepareSource, allow_local: bool, result: WorkspacePrepareCheck,
    ) -> bool {
        match source {
            WorkspacePrepareSource::Init => result is Ready,
            WorkspacePrepareSource::Clone { url, reference } =>
                result == (WorkspacePrepareCheck::Git { url, reference, allow_local }),
            WorkspacePrepareSource::Snapshot { url, reference } =>
                result == (WorkspacePrepareCheck::Git { url, reference, allow_local: false }),
            WorkspacePrepareSource::Archive { url, commit } =>
                result == (WorkspacePrepareCheck::Archive { url, commit }),
        }
    }

    pub open spec fn workspace_optional_receipt_rule(observed: Option<bool>, result: bool) -> bool {
        result <==> observed.is_none() || observed == Some(true)
    }

    pub open spec fn workspace_stored_failure_rule(
        failure: Option<WorkspaceStoredFailure>, expected: Option<&[u8]>, result: WorkspaceFailureDisposition,
    ) -> bool {
        let valid = failure.is_some() && crate::admission::journal_failure_rule(
            failure.unwrap().code@, failure.unwrap().detail, failure.unwrap().retryable, expected, true,
        );
        &&& (result is Missing <==> failure.is_none())
        &&& (result is Retain <==> valid)
        &&& (result is Invalid <==> failure.is_some() && !valid)
    }

    pub open spec fn shared_move_component_rule<C>(component: Option<C>, result: Result<C, ()>) -> bool {
        &&& (result.is_err() <==> component.is_none())
        &&& (result.is_ok() ==> component == Some(result.unwrap()))
    }
}
