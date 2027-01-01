use cma_sandbox_adapter::hosted_control_correlation_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_file_read_receipt(requested: &str, observed: &str, maximum: u64, received: u64) {
    let fits = file_read_receipt_matches(requested, observed, maximum, received);
    assert(fits ==> requested@ == observed@ && received <= maximum);
    let exact = file_read_receipt_matches("a", "a", 8, 8);
    assert(exact); // checks file_read_receipt_rule with check_file_read_receipt in control_correlation_policy::file_read_binding_margins_and_legacy_schema
    let oversized = file_read_receipt_matches("a", "a", 8, 9);
    assert(!oversized);
}

pub fn check_hosted_mutation_receipt(fence: u64, operation: &str, actual_fence: u64, actual_operation: &str) {
    let exact = hosted_mutation_receipt_matches(fence, operation, actual_fence, actual_operation);
    assert(exact ==> fence == actual_fence && operation@ == actual_operation@);
    let accepted = hosted_mutation_receipt_matches(31, "rotate", 31, "rotate");
    assert(accepted); // checks hosted_mutation_receipt_rule with check_hosted_mutation_receipt in control_correlation_policy::credential_route_and_mutation_receipt_require_exact_authority
    let stale = hosted_mutation_receipt_matches(31, "rotate", 30, "rotate");
    assert(!stale);
}

pub fn check_prepared_slot_workspace(workspace: &str, retained: &str) {
    let matches = prepared_slot_workspace_matches(workspace, retained);
    assert(matches ==> workspace@ == retained@);
    let exact = prepared_slot_workspace_matches("w", "w");
    assert(exact); // checks prepared_slot_workspace_rule with check_prepared_slot_workspace in control_correlation_policy::prepared_slot_resources_require_the_retained_workspace_and_slot
    assert("w"@ != "v"@) by(compute);
    let other = prepared_slot_workspace_matches("w", "v");
    assert(!other);
}

pub fn check_hosted_reopen_outcome(expected: Option<&str>, outcome: HostedReopenOutcome<'_>) {
    let valid = hosted_reopen_outcome_matches(expected, outcome);
    assert(valid ==> expected is Some); // checks hosted_reopen_outcome_rule with check_hosted_reopen_outcome in control_correlation_policy::hosted_reopen_reply_requires_a_requested_slot_and_exact_conversation_or_fault
    let exact = hosted_reopen_outcome_matches(Some("retained"), HostedReopenOutcome::Reopened("retained"));
    assert(exact);
    let foreign_slot = hosted_reopen_outcome_matches(None, HostedReopenOutcome::Fault("provider_error"));
    assert(!foreign_slot);
    assert("elsewhere"@ != "retained"@) by(compute);
    let foreign_conversation = hosted_reopen_outcome_matches(Some("retained"), HostedReopenOutcome::Reopened("elsewhere"));
    assert(!foreign_conversation);
}

pub fn check_hosted_stop_receipt(requested: &str, observed: &str, live_processes: u32) {
    let valid = hosted_stop_receipt_matches(requested, observed, live_processes);
    assert(valid ==> requested@ == observed@ && live_processes == 0);

    let exact = hosted_stop_receipt_matches("agent-1", "agent-1", 0);
    assert(exact); // checks hosted_stop_receipt_rule with check_hosted_stop_receipt in control_correlation_policy::stop_receipt_requires_exact_slot_and_zero_processes

    assert("agent-1"@ != "Agent-1"@) by(compute);
    let foreign = hosted_stop_receipt_matches("agent-1", "Agent-1", 0);
    let live = hosted_stop_receipt_matches("agent-1", "agent-1", 1);
    assert(!foreign && !live);
}

pub fn check_hosted_reopen_receipt(requested: &str, observed: &str, conversation: &str) {
    use HostedReopenOutcome::{Fault, Reopened};

    let original = hosted_reopen_receipt_matches(requested, observed, conversation, Reopened(conversation));
    assert(original ==> requested@ == observed@);

    assert("gone"@.len() > 0) by(compute);
    assert(""@.len() == 0) by(compute);
    assert("a"@ != "b"@) by(compute);
    assert("c"@ != "other"@) by(compute);
    let exact = hosted_reopen_receipt_matches("a", "a", "c", Reopened("c"));
    let fault = hosted_reopen_receipt_matches("a", "a", "c", Fault("gone"));
    assert(exact && fault); // checks hosted_reopen_receipt_rule with check_hosted_reopen_receipt in control_correlation_policy::reopen_receipt_preserves_slot_and_outcome_evidence

    let foreign = hosted_reopen_receipt_matches("a", "b", "c", Fault("gone"));
    let wrong = hosted_reopen_receipt_matches("a", "a", "c", Reopened("other"));
    let empty = hosted_reopen_receipt_matches("a", "a", "c", Fault(""));
    assert(!foreign && !wrong && !empty);
}

pub fn check_hosted_transport_workspace_identity(id: &str, name: &str, observed_id: &str, observed_name: &str) {
    let valid = hosted_transport_workspace_identity_matches(id, name, observed_id, observed_name);
    assert(valid ==> id@ == observed_id@ && name@ == observed_name@);

    let exact = hosted_transport_workspace_identity_matches("ws", "main", "ws", "main");
    assert(exact); // checks hosted_transport_workspace_identity_rule with check_hosted_transport_workspace_identity in control_correlation_policy::transport_workspace_receipt_echoes_identity

    assert("ws"@ != "other"@) by(compute);
    assert("main"@ != "Main"@) by(compute);
    let foreign = hosted_transport_workspace_identity_matches("ws", "main", "other", "main");
    let renamed = hosted_transport_workspace_identity_matches("ws", "main", "ws", "Main");
    assert(!foreign && !renamed);
}

pub fn check_hosted_transport_workspace_source(expected: &str, observed: Option<&str>) {
    use HostedWorkspaceSource::{PublicSnapshot, Snapshot};

    let valid = hosted_transport_workspace_source_matches(PublicSnapshot(expected), observed);
    assert(valid ==> observed is Some && expected@ == observed->0@);

    let exact = hosted_transport_workspace_source_matches(PublicSnapshot("echo-only"), Some("echo-only"));
    assert(exact); // checks hosted_transport_workspace_source_rule with check_hosted_transport_workspace_source in control_correlation_policy::transport_workspace_source_preserves_snapshot_echo

    assert("ref"@ != "other"@) by(compute);
    let foreign = hosted_transport_workspace_source_matches(PublicSnapshot("ref"), Some("other"));
    let missing = hosted_transport_workspace_source_matches(Snapshot, None);
    let unsolicited = hosted_transport_workspace_source_matches(HostedWorkspaceSource::None, Some("ref"));
    assert(!foreign && !missing && !unsolicited);
}

pub fn check_hosted_resource_slot(requested: &str, observed: &str) {
    let valid = hosted_resource_slot_matches(requested, observed);
    assert(valid ==> requested@ == observed@);

    let exact = hosted_resource_slot_matches("agent-1", "agent-1");
    assert(exact); // checks hosted_resource_slot_rule with check_hosted_resource_slot in control_correlation_policy::resource_receipt_matches_slot_operation_and_base

    assert("agent-1"@ != "agent-2"@) by(compute);
    let foreign = hosted_resource_slot_matches("agent-1", "agent-2");
    assert(!foreign);
}

pub fn check_hosted_resource_operation(requested: Option<&str>, observed: Option<&str>) {
    let valid = hosted_resource_operation_matches(requested, observed);
    assert(valid ==> observed is Some && (requested is Some ==> requested->0@ == observed->0@));

    let exact = hosted_resource_operation_matches(None, Some("original"));
    assert(exact); // checks hosted_resource_operation_rule with check_hosted_resource_operation in control_correlation_policy::resource_receipt_matches_slot_operation_and_base

    let missing = hosted_resource_operation_matches(None, None);
    assert(!missing);
    assert("original"@ != "foreign"@) by(compute);
    let foreign = hosted_resource_operation_matches(Some("original"), Some("foreign"));
    assert(!foreign);
}

pub fn check_hosted_resource_base(requested: &str, observed: &str) {
    let valid = hosted_resource_base_matches(requested, observed);
    assert(valid ==> observed.spec_bytes().len() == 40 || observed.spec_bytes().len() == 64);

    let resolved = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    proof {
        reveal_strlit("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        assert(resolved@ =~= Seq::new(40, |i: int| 'b'));
        assert(vstd::utf8::is_ascii_chars(resolved@));
        vstd::utf8::is_ascii_chars_encode_utf8(resolved@);
        assert(resolved.spec_bytes() =~= Seq::new(40, |i: int| 98u8));
    }
    let exact = hosted_resource_base_matches(resolved, resolved);
    assert(exact); // checks hosted_resource_base_rule with check_hosted_resource_base in control_correlation_policy::resource_receipt_matches_slot_operation_and_base

    proof {
        reveal_strlit("HEAD");
        assert("HEAD"@ =~= seq!['H', 'E', 'A', 'D']);
        assert(vstd::utf8::is_ascii_chars("HEAD"@));
        vstd::utf8::is_ascii_chars_encode_utf8("HEAD"@);
        assert("HEAD".spec_bytes() =~= seq![72u8, 69, 65, 68]);
    }
    let missing = hosted_resource_base_matches(resolved, "HEAD");
    assert(!missing);
}

pub fn check_hosted_file_mutation_paths(
    requested: &str, observed: &str, destination: Option<(&str, &str)>,
) {
    let valid = hosted_file_mutation_paths_match(requested, observed, destination);
    assert(valid ==> requested@ == observed@);
    assert(valid && destination is Some ==> (destination->0).0@ == (destination->0).1@);

    let exact = hosted_file_mutation_paths_match("old", "old", Some(("new", "new")));
    assert(exact); // checks hosted_file_mutation_paths_rule with check_hosted_file_mutation_paths in control_correlation_policy::file_mutation_receipt_echoes_supplied_paths

    assert("old"@ != "other"@) by(compute);
    assert("new"@ != "other"@) by(compute);
    let foreign_source = hosted_file_mutation_paths_match("old", "other", None);
    let foreign_destination = hosted_file_mutation_paths_match("old", "old", Some(("new", "other")));
    assert(!foreign_source && !foreign_destination);
}

pub fn check_hosted_file_list_receipt(directory: &str, observed: &str, count: usize, limit: usize) {
    let valid = hosted_file_list_receipt_matches(directory, observed, count, limit);
    assert(valid ==> directory@ == observed@ && count <= limit);

    let full = hosted_file_list_receipt_matches("dir", "dir", 10_000, 10_000);
    assert(full); // checks hosted_file_list_receipt_rule with check_hosted_file_list_receipt in control_correlation_policy::file_list_receipt_keeps_directory_and_limit

    let over = hosted_file_list_receipt_matches("dir", "dir", 10_001, 10_000);
    assert(!over);
}

pub fn check_hosted_file_list_entry() {
    let parent = [100u8];
    let name = [120u8];
    let path = [100u8, 47, 120];
    let exact = hosted_file_list_entry_matches(&parent, &name, &path);
    assert(exact); // checks hosted_file_list_entry_rule with check_hosted_file_list_entry in control_correlation_policy::file_list_entry_binds_original_parent_and_single_name

    let foreign = hosted_file_list_entry_matches(&parent, &name, &[101u8, 47, 120]);
    let dot = hosted_file_list_entry_matches(&[], &[46u8], &[46u8]);
    let slash = hosted_file_list_entry_matches(&parent, &[47u8, 120], &[100u8, 47, 47, 120]);
    assert(!foreign && !dot && !slash);
}

pub fn check_hosted_file_write_size(decoded: u64, observed: u64) {
    let valid = hosted_file_write_size_matches(decoded, observed);
    assert(valid ==> decoded == observed);
    let exact = hosted_file_write_size_matches(1, 1);
    assert(exact); // checks hosted_file_write_size_rule with check_hosted_file_write_size in control_correlation_policy::file_write_evidence_echoes_exact_size_and_digest
    let short = hosted_file_write_size_matches(1, 0);
    let long = hosted_file_write_size_matches(1, 2);
    assert(!short && !long);
}

pub fn check_hosted_receipt_digest(computed: &str, observed: &str) {
    let valid = hosted_receipt_digest_matches(computed, observed);
    assert(valid ==> computed@ == observed@);
    let exact = hosted_receipt_digest_matches("value", "value");
    assert(exact); // checks hosted_receipt_digest_rule with check_hosted_receipt_digest in control_correlation_policy::file_write_evidence_echoes_exact_size_and_digest
    assert("value"@ != "Value"@) by(compute);
    let foreign = hosted_receipt_digest_matches("value", "Value");
    assert(!foreign);
}

pub fn check_hosted_browser_receiver(slot: &str, boot: &str, observed_slot: &str, observed_boot: &str) {
    let valid = hosted_browser_receiver_matches(slot, boot, observed_slot, observed_boot);
    assert(valid ==> slot@ == observed_slot@ && boot@ == observed_boot@);
    let exact = hosted_browser_receiver_matches("agent", "boot", "agent", "boot");
    assert(exact); // checks hosted_browser_receiver_rule with check_hosted_browser_receiver in control_correlation_policy::browser_receipts_keep_receiver_and_context
    assert("boot"@ != "replacement"@) by(compute);
    let foreign = hosted_browser_receiver_matches("agent", "boot", "agent", "replacement");
    assert(!foreign);
}

pub fn check_hosted_browser_control_refs() {
    let exact = hosted_browser_control_refs_match(Some("ctx"), "ctx", Some("op"), Some("op"));
    assert(exact); // checks hosted_browser_control_refs_rule with check_hosted_browser_control_refs in control_correlation_policy::browser_receipts_keep_receiver_and_context
    assert("ctx"@ != "foreign"@) by(compute);
    let foreign = hosted_browser_control_refs_match(Some("ctx"), "foreign", None, None);
    let alien_operation = hosted_browser_control_refs_match(None, "ctx", None, Some("op"));
    assert(!foreign && !alien_operation);
}

pub fn check_hosted_browser_observation_context() {
    use cma_runtime_wire::browser::BrowserState;

    let exact = hosted_browser_observation_context_matches(Some("ctx"), None, BrowserState::Paused, false);
    assert(exact); // checks hosted_browser_observation_context_rule with check_hosted_browser_observation_context in control_correlation_policy::browser_receipts_keep_receiver_and_context

    let has_frame = hosted_browser_observation_context_matches(Some("ctx"), None, BrowserState::Paused, true);
    let ready = hosted_browser_observation_context_matches(Some("ctx"), None, BrowserState::Ready, false);
    assert(!has_frame && !ready);
}

pub fn check_hosted_resource_stall(stall: Option<u16>) {
    let valid = hosted_resource_stall_valid(stall);
    assert(valid && stall is Some ==> stall->0 <= 1_000);
    let full = hosted_resource_stall_valid(Some(1_000));
    assert(full); // checks hosted_resource_stall_rule with check_hosted_resource_stall in control_correlation_policy::skill_archive_and_resource_receipts_keep_original_evidence
    let oversized = hosted_resource_stall_valid(Some(1_001));
    assert(!oversized);
    let absent = hosted_resource_stall_valid(None);
    assert(absent);
}

pub fn check_hosted_reopen_batch() {
    use HostedReopenOutcome::{Fault, Reopened};

    let empty = hosted_reopen_batch_matches(&[], &[]);
    assert(empty); // checks hosted_reopen_batch_rule with check_hosted_reopen_batch in control_correlation_policy::reopen_batch_keeps_unique_positions_and_complete_outcomes

    assert("a"@ != "b"@) by(compute);
    assert("c"@ != "d"@) by(compute);
    assert("gone"@.len() > 0) by(compute);
    let plans = [("a", "c"), ("b", "d")];
    let replies = [("a", Reopened("c")), ("b", Fault("gone"))];
    let exact = hosted_reopen_batch_matches(&plans, &replies);
    assert(exact);
    let missing = hosted_reopen_batch_matches(&plans, &[("a", Reopened("c"))]);
    assert(!missing);
    let reordered = hosted_reopen_batch_matches(&plans, &[("b", Fault("gone")), ("a", Reopened("c"))]);
    assert(!reordered);
    let duplicate = hosted_reopen_batch_matches(
        &[("a", "c"), ("a", "d")], &[("a", Reopened("c")), ("a", Reopened("d"))],
    );
    assert(!duplicate);
}

pub fn check_hosted_prepared_session(requested: &str, observed: &str, stream: &[u8; 16]) {
    let valid = hosted_prepared_session_matches(requested, observed, stream);
    assert(valid ==> requested@ == observed@ && (exists|i: int| 0 <= i < 16 && (#[trigger] stream@[i]) != 0));
    let active = [0u8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    proof {
        reveal_strlit("x");
        reveal_strlit("");
        assert("x"@ =~= seq!['x']);
        assert("x".spec_bytes().len() == 1) by(compute);
        assert("".spec_bytes().len() == 0) by(compute);
        assert(active@[15] == 1);
    }
    let exact = hosted_prepared_session_matches("x", "x", &active);
    assert(exact); // checks hosted_prepared_session_rule with check_hosted_prepared_session in control_correlation_policy::prepared_session_keeps_conversation_and_non_nil_stream
    let zero = [0u8; 16];
    assert forall|i: int| 0 <= i < 16 implies (#[trigger] zero@[i]) == 0 by { }
    let nil = hosted_prepared_session_matches("x", "x", &zero);
    let empty = hosted_prepared_session_matches("", "", &active);
    assert(!nil);
    assert(!empty);
}


pub fn check_hosted_workspace_receipt_admission(commit: &[u8])
    requires cma_sandbox_adapter::hosted_reply_policy::hosted_git_revision_id_rule(commit@, true),
{
    let receipt = WorkspaceReceiptView { id: "ws", name: "main", resolved_commit: commit,
        source_commit: Some("retained"), absolute_path: true };
    let accepted = hosted_workspace_receipt_admission("ws", "main", HostedWorkspaceSource::PublicSnapshot("retained"), receipt);
    let wrong_source = hosted_workspace_receipt_admission("ws", "main", HostedWorkspaceSource::PublicSnapshot("other"), receipt);
    let relative = hosted_workspace_receipt_admission("ws", "main", HostedWorkspaceSource::PublicSnapshot("retained"), WorkspaceReceiptView { absolute_path: false, ..receipt });
    assert(accepted && !wrong_source && !relative); // checks hosted_workspace_receipt_admission_rule with check_hosted_workspace_receipt_admission in control_correlation_policy::workspace_receipt_requires_all_original_observations
}

pub fn check_hosted_resource_receipt_admission(base: &str)
    requires cma_sandbox_adapter::hosted_reply_policy::hosted_git_revision_id_rule(base.spec_bytes(), true),
{
    use HostedResourceReceiptFacts::*;
    use HostedResourceReceiptPlan::*;
    let branch = hosted_resource_receipt_admission("slot", "slot", Some("operation"), base, base, LookupBranch(Some("operation")));
    let wrong_agent = hosted_resource_receipt_admission("slot", "other", Some("operation"), base, base, InspectShape);
    let wrong_home = hosted_resource_receipt_admission("slot", "slot", Some("operation"), base, base, InspectHomeSuffix(false));
    assert(hosted_resource_requested_base_rule(base, base, true, true));
    assert(hosted_resource_base_rule(base, base, true));
    assert("slot"@ != "other"@) by(compute);
    assert(branch == ReadWorktreeSuffix && wrong_agent == Refuse && wrong_home == Refuse); // checks hosted_resource_receipt_admission_rule with check_hosted_resource_receipt_admission in control_correlation_policy::resource_receipt_keeps_all_scope_observations
}

pub fn check_hosted_prepared_install_evidence() {
    let same = hosted_prepared_install_evidence("original", "original", &[], 0);
    let foreign = hosted_prepared_install_evidence("original", "other", &[], 0);
    let incomplete = hosted_prepared_install_evidence("original", "original", &[], 1);
    assert(same && !foreign && !incomplete); // checks hosted_prepared_install_evidence_rule with check_hosted_prepared_install_evidence in control_correlation_policy::prepared_install_requires_digest_and_complete_commands
}

pub fn check_hosted_mutation_admission(expected_fence: u64, actual_fence: u64, expected: &str, actual: &str, evidence: bool) {
    let observe = || -> (observed: bool) ensures observed == evidence { evidence };
    let accepted = hosted_mutation_admission(expected_fence, expected, actual_fence, actual, observe);
    let ghost exact = expected_fence == actual_fence && expected@ == actual@ && evidence;
    assert(accepted == exact); // checks hosted_mutation_admission_rule with check_hosted_mutation_admission in control_correlation_policy::mutation_admission_preserves_lazy_authority_order
}

pub fn check_hosted_mutation_home_admission() {
    use HostedMutationHomeFacts::*;
    use HostedMutationHomePlan::*;
    let home = hosted_mutation_home_admission(true, Home { configured: Some("configured"), fixture: Some("fixture") });
    let missing = hosted_mutation_home_admission(true, Home { configured: None, fixture: None });
    let irrelevant = hosted_mutation_home_admission(false, BeforeHome);
    let mismatch = hosted_mutation_home_admission(true, Receipt(false));
    assert(home == InspectReceipt("configured") && missing == MissingHome && irrelevant == Accepted && mismatch == Mismatch); // checks hosted_mutation_home_admission_rule with check_hosted_mutation_home_admission in control_correlation_policy::mutation_home_requires_the_original_resource_receipt
}

pub fn check_hosted_mutation_evidence_admission() {
    use HostedMutationEvidence::*;
    let bootstrap = hosted_mutation_evidence_admission(Bootstrap { workspace: true, commands: false });
    let resources = hosted_mutation_evidence_admission(PrepareResources { resources: false, session: true });
    let stopped = hosted_mutation_evidence_admission(Stop(true));
    let mismatch = hosted_mutation_evidence_admission(Mismatched);
    assert(!bootstrap && !resources && stopped && !mismatch); // checks hosted_mutation_evidence_admission_rule with check_hosted_mutation_evidence_admission in control_correlation_policy::receipt_evidence_requires_every_selected_observation
}

pub fn check_hosted_reply_admission() {
    use HostedReplyEvidence::*;
    let browser = hosted_reply_admission(BrowserControl { receiver: true, references: true, context_id: false, control: true });
    let write = hosted_reply_admission(WriteAgentFile { receipt: true, digest_shape: true, decoded: true, size: false, digest: true });
    let failure = hosted_reply_admission(Failure(false));
    let exact = hosted_reply_admission(ListAgentFiles { header: true, entries: true });
    assert(!browser && !write && !failure && exact); // checks hosted_reply_admission_rule with check_hosted_reply_admission in control_correlation_policy::receipt_evidence_requires_every_selected_observation
}

pub fn check_hosted_file_entries_admission(name: &str, path: &str) {
    let rows = [(name, path)];
    let invalid = |_: &str| -> (accepted: bool) ensures !accepted { false };
    let directory: &str = "";
    let result = hosted_file_entries_admission(directory, &rows, invalid);
    let empty = hosted_file_entries_admission(directory, &[], invalid);
    assert(!result && empty) by { // checks hosted_file_entries_admission_rule with check_hosted_file_entries_admission in control_correlation_policy::receipt_evidence_requires_every_selected_observation
        assert(!invalid.ensures((path,), true));
        assert(!hosted_file_entry_accepted(directory, rows@[0], invalid));
    };
}
}
