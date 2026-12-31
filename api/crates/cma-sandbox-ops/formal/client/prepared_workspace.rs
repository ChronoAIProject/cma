use cma_runtime_wire::{runtime::CommandReceipt, workspace::{WorkspaceRequest, WorkspaceSetupRequest, WorkspaceSource}};
use cma_sandbox_ops::workspace_worker::prepared_rules::*;

verus! {

pub fn check_prepared_transfer_rule(index: Option<u16>, recovering: bool) {
    let admitted = admits_prepared_transfer(index, recovering);
    assert(admitted ==> index == Some(0u16) && !recovering); // checks prepared_transfer_rule with check_prepared_transfer_rule in prepared_workspace::only_the_first_profile_workspace_can_transfer
    let first = admits_prepared_transfer(Some(0), false);
    assert(first);
    let recovery = admits_prepared_transfer(Some(0), true);
    assert(!recovery);
}

pub fn check_prepared_observation_rule(observed: ObservedRuntime<'_>, sandbox: &str) {
    let ghost observed_sandbox = observed.sandbox_id;
    let accepted = matches_prepared_observation(observed, "runtime", sandbox, Some(3), true);
    assert(accepted ==> observed_sandbox@ == sandbox@); // checks prepared_observation_rule with check_prepared_observation_rule in prepared_workspace::runtime_inspection_preserves_refusal_order
    let exact = matches_prepared_observation(ObservedRuntime {
        handle: "runtime", sandbox_id: "sandbox", generation: 3, running: true,
    }, "runtime", "sandbox", Some(3), true);
    assert(exact);
    let missing_boot = matches_prepared_observation(ObservedRuntime {
        handle: "runtime", sandbox_id: "sandbox", generation: 3, running: true,
    }, "runtime", "sandbox", Some(3), false);
    assert(!missing_boot);
}

pub fn check_prepared_readiness_rule(process: Option<bool>, restoring: bool) {
    let accepted = prepared_readiness(process, true, true, restoring);
    assert(accepted == PreparedReadiness::Ready ==> process == Some(true) && !restoring); // checks prepared_readiness_rule with check_prepared_readiness_rule in prepared_workspace::runtime_inspection_preserves_refusal_order
    let ready = prepared_readiness(Some(true), true, true, false);
    assert(ready == PreparedReadiness::Ready);
    let invalid = prepared_readiness(None, false, false, true);
    assert(invalid == PreparedReadiness::InvalidIdentity);
    let displaced = prepared_readiness(Some(false), true, true, false);
    assert(displaced == PreparedReadiness::Unavailable);
}

pub fn check_prepared_publication_inputs_rule(workspace_id: &str, execution: Option<u64>) {
    let inputs = prepared_publication_inputs(workspace_id, execution);
    assert(inputs.is_some() <==> execution.is_some());
    if let Some((retained, names)) = inputs {
        assert(retained == execution.unwrap());
        assert(names.prepare@ == "workspace:"@ + workspace_id@ + ":prepare:v1"@); // checks prepared_publication_inputs_rule with check_prepared_publication_inputs_rule in prepared_workspace::publication_requires_exact_empty_workspace_receipts
        assert(names.setup@ == "workspace:"@ + workspace_id@ + ":setup:v1"@);
    }
}

pub fn check_prepared_publication_rule(source: PreparedPublicationSource, commands: usize, credentials: usize, prepare: bool, setup: bool) {
    let accepted = admits_prepared_publication(source, commands, credentials, prepare, setup);
    assert(accepted ==> source == PreparedPublicationSource::Empty && commands == 0 && credentials == 0 && prepare && setup); // checks prepared_publication_rule with check_prepared_publication_rule in prepared_workspace::publication_requires_exact_empty_workspace_receipts
    let exact = admits_prepared_publication(PreparedPublicationSource::Empty, 0, 0, true, true);
    assert(exact);
    let unproved = admits_prepared_publication(PreparedPublicationSource::Empty, 0, 0, true, false);
    assert(!unproved);
    let repository = admits_prepared_publication(PreparedPublicationSource::Repository, 0, 0, true, true);
    assert(!repository);
}

pub fn check_prepared_receipt_key_rule(request: WorkspaceReceiptKey<'_>, receipt: WorkspaceReceiptKey<'_>) {
    let ghost expected = request.request_sha256;
    let ghost reported = receipt.request_sha256;
    let accepted = same_workspace_receipt_key(request, receipt);
    assert(accepted ==> expected@ == reported@); // checks prepared_receipt_key_rule with check_prepared_receipt_key_rule in prepared_workspace::prepare_receipts_bind_the_entire_request_identity
    let exact = same_workspace_receipt_key(
        WorkspaceReceiptKey { operation_id: "op", request_sha256: "digest", workspace_id: "id" },
        WorkspaceReceiptKey { operation_id: "op", request_sha256: "digest", workspace_id: "id" },
    );
    assert(exact);
    let foreign = same_workspace_receipt_key(
        WorkspaceReceiptKey { operation_id: "op", request_sha256: "digest", workspace_id: "id" },
        WorkspaceReceiptKey { operation_id: "op", request_sha256: "digest", workspace_id: "other" },
    );
    assert(!foreign);
}

pub fn check_prepared_tree_rule(expected: &str, reported: Option<&str>, resolved: &str) {
    let accepted = matches_prepared_tree("project", "/project", "project", "/project", resolved,
        PreparedSource::ConnectedRepository(Some(expected)), reported);
    assert(accepted ==> reported.is_some() && reported.unwrap()@ == expected@); // checks prepared_tree_rule with check_prepared_tree_rule in prepared_workspace::prepare_receipts_bind_the_entire_request_identity
    let exact = matches_prepared_tree("project", "/project", "project", "/project", resolved,
        PreparedSource::NoSourceCommit, None);
    assert(exact == prepared_commit_text(resolved));
    let invented = matches_prepared_tree("project", "/project", "project", "/project", resolved,
        PreparedSource::NoSourceCommit, Some("commit"));
    assert(!invented);
}

pub fn check_prepared_receive_rule(request: &WorkspaceRequest, receipt: PreparedTreeReceipt<'_>, path: &str) {
    let ghost observed = prepared_commit_value(receipt.source_commit);
    let ghost name = receipt.name@;
    let ghost recorded_path = receipt.path@;
    let ghost resolved = receipt.resolved_commit;
    let accepted = matches_prepared_receipt(request, path, receipt);
    if let WorkspaceSource::RepositorySnapshot { reference, .. } = &request.source {
        let ghost expected = match reference { Some(reference) => Some(reference@), None => None };
        assert(accepted && request.repository_connection_id.is_some() ==> observed == expected); // checks prepared_receive_rule with check_prepared_receive_rule in prepared_workspace::prepare_receipts_bind_the_entire_request_identity
    }
    if let WorkspaceSource::PublicRepositorySnapshot { commit, .. } = &request.source {
        assert(accepted ==> observed == Some(commit@));
    }
    assert(accepted ==> name == request.name@ && recorded_path == path@);
    assert(accepted ==> resolved@.len() > 0);
}

pub fn check_workspace_hex_rule(value: &[u8], length: usize) {
    let accepted = workspace_hex(value, length);
    assert(!accepted || value@.len() == length); // checks workspace_hex_rule with check_workspace_hex_rule in prepared_workspace::workspace_receipt_hex_preserves_legacy_spelling
    let mixed = workspace_hex(&[b'A', b'1', b'f'], 3);
    assert(mixed);
    let invalid = workspace_hex(&[b'G'], 1);
    assert(!invalid);
}

pub fn check_workspace_commit_rule(commit: &[u8]) {
    let accepted = valid_commit(commit);
    assert(accepted ==> commit@.len() == 40 || commit@.len() == 64); // checks workspace_commit_rule with check_workspace_commit_rule in prepared_workspace::workspace_receipt_hex_preserves_legacy_spelling
    let valid = valid_commit(&[b'A'; 40]);
    assert(valid);
    let short = valid_commit(&[b'a'; 39]);
    assert(!short);
}

pub fn check_workspace_sha256_rule(digest: &[u8]) {
    let accepted = valid_sha256(digest);
    assert(accepted ==> digest@.len() == 64); // checks workspace_sha256_rule with check_workspace_sha256_rule in prepared_workspace::workspace_receipt_hex_preserves_legacy_spelling
    let valid = valid_sha256(&[b'9'; 64]);
    assert(valid);
    let short = valid_sha256(&[b'9'; 63]);
    assert(!short);
}

pub fn check_prepared_command_count_rule(expected: usize, actual: usize) {
    let matches = matches_prepared_command_count(expected, actual);
    assert(matches ==> actual == expected); // checks prepared_command_count_rule with check_prepared_command_count_rule in prepared_workspace::setup_receipts_require_exact_successful_command_proof
    let exact = matches_prepared_command_count(2, 2);
    assert(exact);
    let missing = matches_prepared_command_count(2, 1);
    assert(!missing);
}

pub fn check_prepared_command_rule(position: usize, index: u32, exit: i32, stdout: &[u8], stderr: &[u8]) {
    let accepted = matches_prepared_command(position, index, exit, stdout, stderr);
    assert(accepted ==> exit == 0); // checks prepared_command_rule with check_prepared_command_rule in prepared_workspace::setup_receipts_require_exact_successful_command_proof
    let digest = [b'0'; 64];
    let success = matches_prepared_command(7, 7, 0, &digest, &digest);
    assert(success);
    let reordered = matches_prepared_command(7, 8, 0, &digest, &digest);
    assert(!reordered);
}

pub fn check_prepared_setup_rule(
    request: &WorkspaceSetupRequest,
    observed: WorkspaceReceiptKey<'_>,
    commands: &[CommandReceipt],
) {
    let ghost key = (observed.operation_id@, observed.request_sha256@, observed.workspace_id@);
    let accepted = matches_prepared_setup(request, observed, commands);
    assert(accepted ==> forall |i: int| 0 <= i < commands@.len() ==> (#[trigger] commands@[i]).exit_code == 0); // checks prepared_setup_rule with check_prepared_setup_rule in prepared_workspace::setup_receipts_require_exact_successful_command_proof
    assert(accepted ==> key == (request.operation_id@, request.request_sha256@, request.workspace_id@));
    assert(accepted ==> commands@.len() == request.commands@.len());
    assert(accepted ==> forall |i: int| 0 <= i < commands@.len() ==> (#[trigger] commands@[i]).index as int == i % 0x1_0000_0000);
    if !commands.is_empty() {
        let last = commands.len() - 1;
        assert(accepted ==> commands@[last as int].exit_code == 0);
    }
    assert(key == (request.operation_id@, request.request_sha256@, request.workspace_id@)
        && commands@.len() == 0 && request.commands@.len() == 0 ==> accepted);
}

}
