use cma_operation_runner::fenced_timeout::create_workspace_prepared::*;
use cma_operation_runner::workspace::Command;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_prepared_transfer_open() {
    let first = prepared_transfer_open(Some(0), false);
    let later = prepared_transfer_open(Some(1), false);
    let recovery = prepared_transfer_open(Some(0), true);
    let manual = prepared_transfer_open(None, false);
    assert(first && !later && !recovery && !manual); // checks prepared_transfer_open_result with create_workspace_prepared_client::check_prepared_transfer_open in create_workspace_prepared::prepared_discovery_accepts_only_the_first_unrecovered_profile_slot
}

pub fn check_prepared_transfer_read() {
    let present = prepared_transfer_read::<u64, u64>(Ok(Some(7)));
    let absent = prepared_transfer_read::<u64, u64>(Ok(None));
    let error = prepared_transfer_read::<u64, u64>(Err(11));
    assert((present matches PreparedRead::Continue(7)) && absent is Ordinary && (error matches PreparedRead::Error(11))); // checks prepared_transfer_read_result with create_workspace_prepared_client::check_prepared_transfer_read in create_workspace_prepared::prepared_discovery_falls_through_only_on_absence
}

pub fn check_prepared_transfer_settlement() {
    let settled = prepared_transfer_settlement::<u64>(Ok(()));
    let failed = prepared_transfer_settlement::<u64>(Err(13));
    assert(settled == Ok(true) && failed == Err(13)); // checks prepared_transfer_settlement_result with create_workspace_prepared_client::check_prepared_transfer_settlement in create_workspace_prepared::prepared_completion_can_settle_a_retry_without_an_ordinary_send
}

pub fn check_prepared_completion_open() {
    let failed = prepared_completion_open::<u64, u64>(Err(9), None);
    let missing = prepared_completion_open::<u64, u64>(Ok(()), None);
    let accepted = prepared_completion_open::<u64, u64>(Ok(()), Some(12));
    assert((failed matches PreparedCompletionOpening::RetryInspection(9)) && missing is MissingExecution && (accepted matches PreparedCompletionOpening::Validate(12))); // checks prepared_completion_open_result with create_workspace_prepared_client::check_prepared_completion_open in create_workspace_prepared::prepared_inspection_error_wins_over_missing_execution
}

pub fn check_prepared_inspection_action() {
    let binding = PreparedBinding { runtime: "runtime", generation: Some(7), boot: Some("boot") };
    let observed = PreparedRuntime { handle: "runtime", sandbox: "sandbox", generation: 7, running: true };
    let ready = PreparedStatus { installation_ready: true, credential_ready: true, restore_pending: false };
    let not_ready = PreparedStatus { credential_ready: false, ..ready };
    let no_binding = prepared_inspection_action("sandbox", None, observed, None, PreparedProcess::Invalid);
    let no_status = prepared_inspection_action("sandbox", Some(binding), observed, None, PreparedProcess::Invalid);
    let wrong_runtime = prepared_inspection_action("sandbox", Some(binding), PreparedRuntime { generation: 8, ..observed }, Some(ready), PreparedProcess::Invalid);
    let before_process = prepared_inspection_action("sandbox", Some(binding), observed, Some(ready), PreparedProcess::Unread);
    let invalid = prepared_inspection_action("sandbox", Some(binding), observed, Some(not_ready), PreparedProcess::Invalid);
    let foreign = prepared_inspection_action("sandbox", Some(binding), observed, Some(ready), PreparedProcess::Foreign);
    let accepted = prepared_inspection_action("sandbox", Some(binding), observed, Some(ready), PreparedProcess::Same);
    let unready = prepared_inspection_action("sandbox", Some(binding), observed, Some(not_ready), PreparedProcess::Same);
    assert(no_binding is MissingBinding && no_status is MissingStatus && wrong_runtime is Unavailable && before_process is CheckProcess && invalid is InvalidIdentity && foreign is Unavailable && accepted is Ready && unready is Unavailable); // checks prepared_inspection_action_result with create_workspace_prepared_client::check_prepared_inspection_action in create_workspace_prepared::prepared_runtime_checks_identity_before_process_and_readiness
}

pub fn check_prepared_directory_receipt(request: PreparedDirectoryRequest<'_>, observed: PreparedDirectoryReceipt<'_>) {
    let identity = PreparedStepIdentity { operation: "prepare", request_digest: "digest", workspace: "workspace" };
    let exact = PreparedDirectoryRequest { identity, name: "project", source: PreparedSource::Other };
    let receipt = PreparedDirectoryReceipt { identity, name: "project", path: "path", resolved_commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", source_commit: None };
    let good = prepared_directory_receipt_matches(exact, receipt, "path");
    let bad = prepared_directory_receipt_matches(exact, PreparedDirectoryReceipt { identity: PreparedStepIdentity { workspace: "other", ..identity }, ..receipt }, "path");
    let invalid_source = prepared_directory_receipt_matches(exact, PreparedDirectoryReceipt { source_commit: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), ..receipt }, "path");
    let pinned = PreparedDirectoryRequest { source: PreparedSource::Snapshot { reference: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), connected: true }, ..exact };
    let private = PreparedDirectoryRequest { source: PreparedSource::Snapshot { reference: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), connected: false }, ..exact };
    let public = PreparedDirectoryRequest { source: PreparedSource::PublicSnapshot { commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }, ..exact };
    let matching = PreparedDirectoryReceipt { source_commit: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), ..receipt };
    let changed_case = PreparedDirectoryReceipt { source_commit: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"), ..receipt };
    let pinned_good = prepared_directory_receipt_matches(pinned, matching, "path");
    let pinned_wrong = prepared_directory_receipt_matches(pinned, changed_case, "path");
    let private_good = prepared_directory_receipt_matches(private, changed_case, "path");
    let private_missing = prepared_directory_receipt_matches(private, receipt, "path");
    let public_good = prepared_directory_receipt_matches(public, matching, "path");
    let public_wrong = prepared_directory_receipt_matches(public, changed_case, "path");
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@ =~= Seq::new(40, |_: int| 'a'));
        is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".spec_bytes() =~= Seq::new(40, |_: int| b'a'));
        reveal_strlit("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"@ =~= Seq::new(40, |_: int| 'A'));
        is_ascii_spec_bytes("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
        assert("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA".spec_bytes() =~= Seq::new(40, |_: int| b'A'));
        reveal_strlit("workspace"); reveal_strlit("other");
    }
    let compared = prepared_directory_receipt_matches(request, observed, "path");
    assert(good && !bad && !invalid_source && pinned_good && !pinned_wrong && private_good && !private_missing && public_good && !public_wrong && (compared ==> request.identity.operation@ == observed.identity.operation@ && request.identity.request_digest@ == observed.identity.request_digest@ && request.identity.workspace@ == observed.identity.workspace@ && request.name@ == observed.name@)); // checks prepared_directory_receipt_result with create_workspace_prepared_client::check_prepared_directory_receipt in create_workspace_prepared::prepared_directory_receipt_binds_source_and_request
}

pub fn check_prepared_setup_receipt() {
    let identity = PreparedStepIdentity { operation: "setup", request_digest: "digest", workspace: "workspace" };
    let request = PreparedSetupRequest { identity, command_count: 0 };
    let commands: [Command; 0] = [];
    let receipt = PreparedSetupReceipt { identity, commands: &commands };
    let good = prepared_setup_receipt_matches(request, receipt);
    let wrong_count = prepared_setup_receipt_matches(PreparedSetupRequest { command_count: 1, ..request }, receipt);
    let wrong_digest = prepared_setup_receipt_matches(request, PreparedSetupReceipt { identity: PreparedStepIdentity { request_digest: "other", ..identity }, ..receipt });
    let first = Command { index: 0, exit_code: 0, stdout_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", stderr_sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" };
    let second = Command { index: 1, ..first };
    let correct_commands = [first, second];
    let bad_commands = [first, Command { index: 2, ..second }];
    let second_request = PreparedSetupRequest { command_count: 2, ..request };
    let two = prepared_setup_receipt_matches(second_request, PreparedSetupReceipt { identity, commands: &correct_commands });
    let wrong_late = prepared_setup_receipt_matches(second_request, PreparedSetupReceipt { identity, commands: &bad_commands });
    proof {
        reveal_strlit("digest"); reveal_strlit("other");
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@ =~= Seq::new(64, |_: int| 'a'));
        is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".spec_bytes() =~= Seq::new(64, |_: int| b'a'));
    }
    assert(good && !wrong_count && !wrong_digest && two && !wrong_late); // checks prepared_setup_receipt_result with create_workspace_prepared_client::check_prepared_setup_receipt in create_workspace_prepared::prepared_setup_receipt_binds_every_ordered_command
}

pub fn check_prepared_completion_receipts() {
    let identity = PreparedStepIdentity { operation: "prepare", request_digest: "digest", workspace: "workspace" };
    let directory = PreparedDirectoryRequest { identity, name: "project", source: PreparedSource::Other };
    let receipt = PreparedDirectoryReceipt { identity, name: "project", path: "path", resolved_commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", source_commit: None };
    let setup_identity = PreparedStepIdentity { operation: "setup", ..identity };
    let setup = PreparedSetupRequest { identity: setup_identity, command_count: 0 };
    let commands: [Command; 0] = [];
    let setup_receipt = PreparedSetupReceipt { identity: setup_identity, commands: &commands };
    let good = prepared_completion_receipts_match(true, 0, "path", directory, receipt, setup, setup_receipt);
    let credential = prepared_completion_receipts_match(true, 1, "path", directory, receipt, setup, setup_receipt);
    let nonempty = prepared_completion_receipts_match(false, 0, "path", directory, receipt, setup, setup_receipt);
    let wrong_setup = prepared_completion_receipts_match(true, 0, "path", directory, receipt, setup, PreparedSetupReceipt { identity, ..setup_receipt });
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@ =~= Seq::new(40, |_: int| 'a'));
        is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".spec_bytes() =~= Seq::new(40, |_: int| b'a'));
        reveal_strlit("prepare"); reveal_strlit("setup");
    }
    assert(good && !credential && !nonempty && !wrong_setup); // checks prepared_completion_receipts_result with create_workspace_prepared_client::check_prepared_completion_receipts in create_workspace_prepared::prepared_transfer_requires_both_exact_empty_workspace_receipts
}


pub fn check_prepared_inspection_binding() {
    let present = prepared_inspection_binding(Some(7u64));
    let absent = prepared_inspection_binding(None::<u64>);
    assert(present == Ok(7) && (absent matches Err(PreparedInspectionAction::MissingBinding))); // checks prepared_inspection_binding_result with create_workspace_prepared_client::check_prepared_inspection_binding in create_workspace_prepared::prepared_inspection_requires_retained_binding_before_read
}

pub fn check_prepared_process_observation() {
    let invalid = prepared_process_observation::<u64>(Err(9));
    let foreign = prepared_process_observation::<u64>(Ok(false));
    let same = prepared_process_observation::<u64>(Ok(true));
    assert(invalid is Invalid && foreign is Foreign && same is Same); // checks prepared_process_observation_result with create_workspace_prepared_client::check_prepared_process_observation in create_workspace_prepared::prepared_process_observation_preserves_invalid_foreign_and_same
}


pub fn check_prepared_inspection_continuation() {
    let reached = prepared_inspection_continuation(PreparedInspectionAction::CheckProcess, Some(7u64));
    let absent = prepared_inspection_continuation::<u64>(PreparedInspectionAction::CheckProcess, None);
    let no_binding = prepared_inspection_continuation(PreparedInspectionAction::MissingBinding, Some(11u64));
    let no_status = prepared_inspection_continuation(PreparedInspectionAction::MissingStatus, Some(13u64));
    let invalid = prepared_inspection_continuation(PreparedInspectionAction::InvalidIdentity, Some(17u64));
    let unavailable = prepared_inspection_continuation(PreparedInspectionAction::Unavailable, Some(19u64));
    let ready = prepared_inspection_continuation(PreparedInspectionAction::Ready, Some(23u64));
    assert(reached == PreparedInspectionContinuation::Check(7) && absent == PreparedInspectionContinuation::Finish(PreparedInspectionAction::MissingStatus) && no_binding == PreparedInspectionContinuation::Finish(PreparedInspectionAction::MissingBinding) && no_status == PreparedInspectionContinuation::Finish(PreparedInspectionAction::MissingStatus) && invalid == PreparedInspectionContinuation::Finish(PreparedInspectionAction::InvalidIdentity) && unavailable == PreparedInspectionContinuation::Finish(PreparedInspectionAction::Unavailable) && ready == PreparedInspectionContinuation::Finish(PreparedInspectionAction::Ready)); // checks prepared_inspection_continuation_result with create_workspace_prepared_client::check_prepared_inspection_continuation in create_workspace_prepared::prepared_inspection_continuation_reads_only_selected_status
}

pub fn check_prepared_inspection_reply() {
    let binding = prepared_inspection_reply(PreparedInspectionAction::MissingBinding);
    let status = prepared_inspection_reply(PreparedInspectionAction::MissingStatus);
    let invalid = prepared_inspection_reply(PreparedInspectionAction::InvalidIdentity);
    let good = prepared_inspection_reply(PreparedInspectionAction::Ready);
    let unavailable = prepared_inspection_reply(PreparedInspectionAction::Unavailable);
    let unread = prepared_inspection_reply(PreparedInspectionAction::CheckProcess);
    proof {
        reveal_strlit("prepared runtime missing"); reveal_strlit("prepared runtime status missing");
        reveal_strlit("prepared runtime identity invalid"); reveal_strlit("prepared Workspace runtime is no longer ready");
    }
    assert((binding matches Err(PreparedInspectionRefusal::Rejected(detail)) && detail@ == "prepared runtime missing"@) && (status matches Err(PreparedInspectionRefusal::Rejected(detail)) && detail@ == "prepared runtime status missing"@) && (invalid matches Err(PreparedInspectionRefusal::Rejected(detail)) && detail@ == "prepared runtime identity invalid"@) && good is Ok && (unavailable matches Err(PreparedInspectionRefusal::Unavailable(detail)) && detail@ == "prepared Workspace runtime is no longer ready"@) && (unread matches Err(PreparedInspectionRefusal::Unavailable(detail)) && detail@ == "prepared Workspace runtime is no longer ready"@)); // checks prepared_inspection_reply_result with create_workspace_prepared_client::check_prepared_inspection_reply in create_workspace_prepared::prepared_inspection_reply_keeps_exact_refusal
}

}
