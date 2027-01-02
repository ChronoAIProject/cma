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
    proof {
        reveal_strlit("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"@ =~= Seq::new(40, |_: int| 'a'));
        is_ascii_spec_bytes("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".spec_bytes() =~= Seq::new(40, |_: int| b'a'));
        reveal_strlit("workspace"); reveal_strlit("other");
    }
    let compared = prepared_directory_receipt_matches(request, observed, "path");
    assert(good && !bad && !invalid_source && (compared ==> request.identity.operation@ == observed.identity.operation@ && request.identity.request_digest@ == observed.identity.request_digest@ && request.identity.workspace@ == observed.identity.workspace@ && request.name@ == observed.name@)); // checks prepared_directory_receipt_result with create_workspace_prepared_client::check_prepared_directory_receipt in create_workspace_prepared::prepared_directory_receipt_binds_source_and_request
}

pub fn check_prepared_setup_receipt() {
    let identity = PreparedStepIdentity { operation: "setup", request_digest: "digest", workspace: "workspace" };
    let request = PreparedSetupRequest { identity, command_count: 0 };
    let commands: [Command; 0] = [];
    let receipt = PreparedSetupReceipt { identity, commands: &commands };
    let good = prepared_setup_receipt_matches(request, receipt);
    let wrong_count = prepared_setup_receipt_matches(PreparedSetupRequest { command_count: 1, ..request }, receipt);
    let wrong_digest = prepared_setup_receipt_matches(request, PreparedSetupReceipt { identity: PreparedStepIdentity { request_digest: "other", ..identity }, ..receipt });
    proof { reveal_strlit("digest"); reveal_strlit("other"); }
    assert(good && !wrong_count && !wrong_digest); // checks prepared_setup_receipt_result with create_workspace_prepared_client::check_prepared_setup_receipt in create_workspace_prepared::prepared_setup_receipt_binds_every_ordered_command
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

}
