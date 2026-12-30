use cma_operation_runner::workspace::Outcome as WorkspaceOutcome;
use cma_operation_runner::workspace::*;
use cma_operation_runner::workspace::runtime::{classify_runtime_initialization, RuntimeReply};
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{InitializeWorkspacePayload, InitializeWorkspaceReceipt};

verus! {

pub fn check_initialization_outcome(expected: Initialization<'_>) {
    let request = Attempt { authority_fence: 9, ..expected.request };
    let expected = Initialization { request, ..expected };
    let older = Attempt { authority_fence: 8, ..request };
    let wrong = classify_initialization(expected, Reply::Discard(older));
    assert(wrong is Unavailable); // checks initialization_result with check_initialization_outcome in outcome_cases::initialization_discard_binds_all_four_request_fields
    let discard = classify_initialization(expected, Reply::Discard(expected.request));
    assert(discard is Discarded);
    let stale = classify_initialization(expected, Reply::Stale);
    assert(stale is Stale);
}

pub fn check_runtime_evidence_fence(
    request: InitializeWorkspacePayload, receipt: InitializeWorkspaceReceipt,
) {
    let request = FencedRequest::<_, (), ()> {
        authority_fence: 9, request, provenance: None, startup_access_tool: None,
    };
    let stale = FencedReceipt::<_, ()> {
        authority_fence: 8, receipt, runtime_status: None,
    };
    let result = classify_runtime_initialization(
        request.request_identity(), "workspace-2", "checkout", "/home/cma/checkout",
        RuntimeReply::Receipt(stale.reply_evidence()),
    );
    assert(result is InvalidReceipt); // checks runtime_initialization_result with check_runtime_evidence_fence in outcome_cases::initialization_runtime_evidence_uses_the_received_envelope
}

pub fn check_initialization_publication() {
    let refused = initialization_publication::<u8, u8>(WorkspaceOutcome::Complete, Ok(None));
    assert(refused is RetryInvalidReceipt); // checks publication_result with check_initialization_publication in outcome_cases::initialization_publication_requires_a_constructed_workspace

    let ready = initialization_publication::<u8, u8>(WorkspaceOutcome::Complete, Ok(Some(9)));
    assert(ready == Publication::Ready(9u8));
    let invalid = initialization_publication::<u8, u8>(WorkspaceOutcome::InvalidReceipt, Ok(Some(9)));
    assert(invalid is RetryInvalidReceipt);
    let discard = initialization_publication::<u8, u8>(WorkspaceOutcome::Discarded, Err(7));
    assert(discard == Publication::Discard(7u8));
    let unavailable = initialization_publication::<u8, u8>(WorkspaceOutcome::Unavailable, Err(7));
    assert(unavailable == Publication::RetryUnavailable(7u8));
    let stale = initialization_publication::<u8, u8>(WorkspaceOutcome::Stale, Err(7));
    assert(stale is Conflict);
}

pub fn check_initialization_construction_input() {
    let invalid = construction_input::<u8, u8>(WorkspaceOutcome::InvalidReceipt, Ok(9));
    assert(invalid == Ok(None)); // checks construction_input_result with check_initialization_construction_input in outcome_cases::initialization_construction_input_preserves_the_accepted_response

    let valid = construction_input::<u8, u8>(WorkspaceOutcome::Complete, Ok(9));
    assert(valid == Ok(Some(9u8)));
    let error = construction_input::<u8, u8>(WorkspaceOutcome::Discarded, Err(7));
    assert(error == Err(7u8));
}

pub fn check_attempt_authority(expected: Initialization<'_>, receipt: Receipt<'_>) {
    let request = Attempt { authority_fence: 9, ..expected.request };
    let expected = Initialization { request, ..expected };
    let receipt = Receipt {
        attempt: Attempt { authority_fence: 8, ..request },
        ..receipt
    };
    let accepted = classify_initialization(expected, Reply::Receipt(receipt));
    assert(accepted is InvalidReceipt); // checks same_attempt_result with check_attempt_authority in outcome_cases::initialization_discard_binds_all_four_request_fields
}

pub fn check_source_selection(expected: Initialization<'_>, receipt: Receipt<'_>) {
    let request = Initialization { source: Source::Snapshot { reference: None }, ..expected };
    let reply = Reply::Receipt(Receipt { source_commit: None, ..receipt });
    let missing = classify_initialization(request, reply);
    assert(missing is InvalidReceipt); // checks source_result with check_source_selection in outcome_cases::initialization_source_commit_preserves_each_source_rule
}

pub fn check_command_count(expected: Initialization<'_>, receipt: Receipt<'_>, command: Command<'_>) {
    let request = Initialization { command_count: 0, ..expected };
    let reply = Reply::Receipt(Receipt { commands: &[command], ..receipt });
    let accepted = classify_initialization(request, reply);
    assert(accepted is InvalidReceipt); // checks commands_result with check_command_count in outcome_cases::initialization_receipt_matches_each_ordered_command
}

pub fn check_commit_width(expected: Initialization<'_>, receipt: Receipt<'_>) {
    proof { reveal_strlit(""); }
    let empty = classify_initialization(expected, Reply::Receipt(Receipt { resolved_commit: "", ..receipt }));
    assert(empty is InvalidReceipt); // checks hex_result with check_commit_width in outcome_cases::initialization_resolved_commit_uses_ascii_hex_width
}

pub fn check_ascii_folding() {
    let upper = fold_ascii(b'A');
    let after_uppercase = fold_ascii(b'[');
    assert(upper == b'a' && after_uppercase == b'['); // checks folded_ascii with check_ascii_folding in outcome_cases::initialization_source_commit_preserves_each_source_rule
}

pub fn check_case_matching(expected: Initialization<'_>, commit: &str)
    requires hex_result(commit, true, true),
{
    let request = Initialization {
        workspace_id: expected.request.workspace_id,
        name: expected.request.name,
        source: Source::Snapshot { reference: Some(commit) },
        command_count: 0,
        ..expected
    };
    let response = Reply::Receipt(Receipt {
        attempt: request.request,
        path: request.path,
        resolved_commit: commit,
        source_commit: Some(commit),
        commands: &[],
    });
    let equal = classify_initialization(request, response);
    assert(equal is Complete); // checks ascii_case_result with check_case_matching in outcome_cases::initialization_source_commit_preserves_each_source_rule
}

}
