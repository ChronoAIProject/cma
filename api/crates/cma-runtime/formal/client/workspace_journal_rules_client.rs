use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::workspace_journal_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_workspace_replay_header() {
        let original = WorkspaceReplayHeader {
            version: 1, sandbox: b"s", workspace: b"w", operation: b"op", digest: b"sha", kind: b"prepare",
        };
        let foreign = WorkspaceReplayHeader {
            version: 2, sandbox: b"s", workspace: b"w", operation: b"op", digest: b"sha", kind: b"prepare",
        };
        let exact = workspace_replay_header_matches(original, original);
        let altered = workspace_replay_header_matches(original, foreign);
        assert(exact && !altered); // checks workspace_replay_header_rule with workspace_journal_rules_client::check_workspace_replay_header in workspace_journal_rules::journal_replacement_contract
    }

    pub fn check_workspace_replay_publication() {
        use cma_runtime::admission::JournalStatus;
        let initial = workspace_replay_publication(JournalStatus::Started);
        let retained = workspace_replay_publication(JournalStatus::Indeterminate);
        assert(initial is Promote && retained is CompareTerminal); // checks workspace_replay_publication_rule with workspace_journal_rules_client::check_workspace_replay_publication in workspace_journal_rules::journal_replacement_contract
    }

    pub fn check_workspace_replay_latest(count: usize) {
        let missing = workspace_replay_latest(0);
        let latest = workspace_replay_latest(4);
        assert(missing.is_none() && latest == Some(3usize)); // checks workspace_replay_latest_rule with workspace_journal_rules_client::check_workspace_replay_latest in workspace_journal_rules::journal_replacement_contract
        let selected = workspace_replay_latest(count);
        assert(selected.is_some() ==> selected.unwrap() < count);
    }

    pub fn check_workspace_replay_candidate() {
        use cma_runtime::admission::JournalStatus;
        let initial = workspace_replay_candidate_allowed(JournalStatus::Started);
        let retained = workspace_replay_candidate_allowed(JournalStatus::Failed);
        assert(!initial && retained); // checks workspace_replay_candidate_rule with workspace_journal_rules_client::check_workspace_replay_candidate in workspace_journal_rules::journal_replacement_contract
    }

    pub fn check_canonical_journal_name(name: &[u8]) {
        let short = canonical_workspace_journal_name(b"");
        let wrong = [b'0'; 68];
        let invalid = canonical_workspace_journal_name(&wrong);
        assert(!short && !invalid); // checks canonical_workspace_journal_name_rule with workspace_journal_rules_client::check_canonical_journal_name in workspace_journal_rules::journal_file_contract
        let result = canonical_workspace_journal_name(name);
        assert(result ==> name@.len() == 69);
    }

    pub fn check_temporary_journal_name() {
        let short = temporary_workspace_journal_name(b"");
        let wrong = temporary_workspace_journal_name(b"_");
        assert(!short && !wrong); // checks temporary_workspace_journal_name_rule with workspace_journal_rules_client::check_temporary_journal_name in workspace_journal_rules::journal_file_contract
    }

    pub fn check_workspace_journal_name() {
        let invalid = workspace_journal_name(b"");
        let unrelated = workspace_journal_name(b"_");
        assert(invalid.is_none() && unrelated.is_none()); // checks workspace_journal_name_rule with workspace_journal_rules_client::check_workspace_journal_name in workspace_journal_rules::journal_file_contract
    }

    pub fn check_workspace_journal_entry_bound(index: usize) {
        let allowed = workspace_journal_entry_bound(1023);
        let refused = workspace_journal_entry_bound(1024);
        assert(allowed && !refused); // checks workspace_journal_entry_bound_rule with workspace_journal_rules_client::check_workspace_journal_entry_bound in workspace_journal_rules::journal_file_contract
        let result = workspace_journal_entry_bound(index);
        assert(index < 1024 ==> result);
    }

    pub fn check_workspace_journal_bytes() {
        let allowed = workspace_journal_bytes(8388608);
        let too_large = workspace_journal_bytes(8388609);
        assert(allowed && !too_large); // checks workspace_journal_bytes_rule with workspace_journal_rules_client::check_workspace_journal_bytes in workspace_journal_rules::journal_file_contract
    }

    pub fn check_workspace_journal_file() {
        let allowed = workspace_journal_file(true, 8388608);
        let refused = workspace_journal_file(false, 0);
        assert(allowed && !refused); // checks workspace_journal_file_rule with workspace_journal_rules_client::check_workspace_journal_file in workspace_journal_rules::journal_file_contract
    }

    pub fn check_workspace_journal_path() {
        let root = [PathPart::Root];
        let child = [PathPart::Root, PathPart::Normal(b"journal")];
        let allowed = workspace_journal_path_matches(&root, &root);
        let refused = workspace_journal_path_matches(&root, &child);
        assert(allowed && !refused); // checks workspace_journal_path_rule with workspace_journal_rules_client::check_workspace_journal_path in workspace_journal_rules::shared_move_contract
    }

    pub fn check_shared_move_source() {
        let empty: [PathPart; 0] = [];
        let trash = [PathPart::Normal(b".trash")];
        let allowed = shared_move_source_allowed(&empty);
        let refused = shared_move_source_allowed(&trash);
        assert(allowed && !refused); // checks shared_move_source_rule with workspace_journal_rules_client::check_shared_move_source in workspace_journal_rules::shared_move_contract
    }

    pub fn check_shared_move_private() {
        let allowed = shared_move_private(3, 3, None);
        let refused = shared_move_private(3, 4, None);
        assert(allowed is Publish && refused is Refuse); // checks shared_move_private_rule with workspace_journal_rules_client::check_shared_move_private in workspace_journal_rules::shared_move_contract
        let marked = shared_move_private(3, 3, Some(b"workspace"));
        assert(marked is RequireMarker);
    }

    pub fn check_shared_move_marker() {
        let allowed = shared_move_marker_matches(b"workspace", Some(b"workspace"));
        let refused = shared_move_marker_matches(b"workspace", None);
        assert(allowed && !refused); // checks shared_move_marker_rule with workspace_journal_rules_client::check_shared_move_marker in workspace_journal_rules::shared_move_contract
    }

    pub fn check_shared_move_inode() {
        let exact = shared_move_live_inode(2, 2);
        let other = shared_move_live_inode(3, 2);
        assert(exact && !other); // checks shared_move_live_inode_rule with workspace_journal_rules_client::check_shared_move_inode in workspace_journal_rules::shared_move_contract
    }

    pub fn check_shared_move_device() {
        let exact = shared_move_live_device(2, 2);
        let other = shared_move_live_device(3, 2);
        assert(exact && !other); // checks shared_move_live_device_rule with workspace_journal_rules_client::check_shared_move_device in workspace_journal_rules::shared_move_contract
    }

    pub fn check_shared_move_recovery() {
        let present = shared_move_recovery(true);
        let absent = shared_move_recovery(false);
        assert(present == SharedMoveRecovery::Publish && absent == SharedMoveRecovery::RemoveReceipt); // checks shared_move_recovery_rule with workspace_journal_rules_client::check_shared_move_recovery in workspace_journal_rules::journal_publication_contract
    }

    pub fn check_workspace_journal_directory() {
        let directory = workspace_journal_directory(true, false);
        let link = workspace_journal_directory(false, true);
        assert(directory && !link); // checks workspace_journal_directory_rule with workspace_journal_rules_client::check_workspace_journal_directory in workspace_journal_rules::journal_publication_contract
    }

    pub fn check_workspace_journal_path_parts() {
        let exact = workspace_journal_path_parts(Some(9u8), Some(17u8));
        let missing = workspace_journal_path_parts::<u8, u8>(None, None);
        let invalid = workspace_journal_path_parts::<u8, u8>(Some(9), None);
        assert(exact == WorkspaceJournalPathParts::Ready(9u8, 17u8) && missing is MissingParent && invalid is InvalidStem); // checks workspace_journal_path_parts_rule with workspace_journal_rules_client::check_workspace_journal_path_parts in workspace_journal_rules::journal_publication_contract
    }

    pub fn check_workspace_removal_barrier() {
        assert(b"remove"@.len() == 6 && b"prepare"@.len() == 7);
        let removal = workspace_removal_barrier_required(b"remove");
        let preparation = workspace_removal_barrier_required(b"prepare");
        assert(!removal && preparation); // checks workspace_removal_barrier_rule with workspace_journal_rules_client::check_workspace_removal_barrier in workspace_journal_rules::journal_terminal_contract
    }

    pub fn check_workspace_removed_error() {
        assert(b"workspace_removed"@.len() == 17 && b""@.len() == 0);
        let removed = workspace_removed_error(b"workspace_removed");
        let foreign = workspace_removed_error(b"");
        assert(removed && !foreign); // checks workspace_removed_error_rule with workspace_journal_rules_client::check_workspace_removed_error in workspace_journal_rules::journal_terminal_contract
    }

    pub fn check_workspace_terminal_failure() {
        let terminal = workspace_terminal_failure_allowed(false);
        let retry = workspace_terminal_failure_allowed(true);
        assert(terminal && !retry); // checks workspace_terminal_failure_rule with workspace_journal_rules_client::check_workspace_terminal_failure in workspace_journal_rules::journal_terminal_contract
    }

    pub fn check_workspace_terminal_state() {
        let completion = workspace_terminal_state::<u8, u8>(WorkspaceTerminalUpdate::Completion(7));
        let failure = workspace_terminal_state::<u8, u8>(WorkspaceTerminalUpdate::Failure(4));
        let unknown = workspace_terminal_state::<u8, u8>(WorkspaceTerminalUpdate::Indeterminate(3));
        assert(completion.status == WorkspaceTerminalStatus::Completed && completion.receipt == Some(7u8) && completion.failure.is_none() && failure.status == WorkspaceTerminalStatus::Failed && failure.receipt.is_none() && failure.failure == Some(4u8) && unknown.status == WorkspaceTerminalStatus::Indeterminate && unknown.receipt.is_none() && unknown.failure == Some(3u8)); // checks workspace_terminal_state_rule with workspace_journal_rules_client::check_workspace_terminal_state in workspace_journal_rules::journal_terminal_contract
    }

    pub fn check_workspace_journal_commit() {
        let published = workspace_journal_commit::<u8>(Ok(()));
        let refused = workspace_journal_commit(Err(3u8));
        assert(published is Rename && refused == WorkspaceJournalCommit::RemoveAndReport(3u8)); // checks workspace_journal_commit_rule with workspace_journal_rules_client::check_workspace_journal_commit in workspace_journal_rules::journal_terminal_contract
    }
    pub fn check_workspace_observed_entry() {
        let found = workspace_observed_entry::<u8, u8>(WorkspaceJournalObservation::Found(17));
        let missing = workspace_observed_entry::<u8, u8>(WorkspaceJournalObservation::Missing);
        let failed = workspace_observed_entry::<u8, u8>(WorkspaceJournalObservation::Failed(31));
        assert(found == Ok(Some(17u8)) && missing == Ok(None) && failed == Err(31u8)); // checks workspace_observed_entry_rule with workspace_journal_rules_client::check_workspace_observed_entry in workspace_journal_rules::journal_observation_contract
    }

    pub fn check_workspace_observed_absence() {
        let missing = workspace_observed_absence::<u8, u8>(WorkspaceJournalObservation::Missing);
        let failed = workspace_observed_absence::<u8, u8>(WorkspaceJournalObservation::Failed(31));
        assert(missing && !failed); // checks workspace_observed_absence_rule with workspace_journal_rules_client::check_workspace_observed_absence in workspace_journal_rules::journal_observation_contract
    }

    pub fn check_shared_move_artifact() {
        let unbound = shared_move_uses_artifact_name::<u8>(None);
        let bound = shared_move_uses_artifact_name(Some(17u8));
        assert(unbound && !bound); // checks shared_move_artifact_rule with workspace_journal_rules_client::check_shared_move_artifact in workspace_journal_rules::journal_observation_contract
    }
    pub fn check_workspace_request_identity() {
        let fields = WorkspaceRequestIdentity { workspace: b"w", operation: b"o", digest: b"aa" };
        let corrupt: &[u8] = b"";
        assert(fields.digest@.len() == 2 && corrupt@.len() == 0);
        let accepted = workspace_request_identity_matches(fields, fields, fields.digest);
        let refused = workspace_request_identity_matches(fields, fields, corrupt);
        assert(accepted && !refused); // checks workspace_request_identity_rule with workspace_journal_rules_client::check_workspace_request_identity in workspace_journal_rules::journal_request_contract
    }

    pub fn check_workspace_request_name() {
        let missing: [u8; 0] = [];
        let allowed = [b'a'];
        let accepted = workspace_request_name_allowed(&allowed);
        let refused = workspace_request_name_allowed(&missing);
        assert(accepted && !refused); // checks workspace_request_name_rule with workspace_journal_rules_client::check_workspace_request_name in workspace_journal_rules::journal_request_contract
    }

    pub fn check_workspace_prepare_depth() {
        let accepted = workspace_prepare_depth_allowed(1_000);
        let refused = workspace_prepare_depth_allowed(1_001);
        assert(accepted && !refused); // checks workspace_prepare_depth_rule with workspace_journal_rules_client::check_workspace_prepare_depth in workspace_journal_rules::journal_request_contract
    }
}
