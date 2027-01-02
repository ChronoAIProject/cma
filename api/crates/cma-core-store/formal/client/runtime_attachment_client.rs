use cma_core_store::agent_runtime_attachment::rules::*;
use cma_sandbox_domain::{ownership::OwnershipError, status::AgentStatus};
use vstd::prelude::*;

verus! {

proof fn names_differ()
    ensures
        "one"@ != "two"@, "one"@ != "three"@, "two"@ != "three"@,
{
    reveal_strlit("one"); reveal_strlit("two"); reveal_strlit("three");
    assert("one"@[0] != "two"@[0]);
    assert("one"@.len() != "three"@.len() && "two"@.len() != "three"@.len());
}

fn only_version_one_with_positive_numbers() {
    let good = AttachmentNumbers { version: Some(1), provision_generation: Some(6), authority_fence: Some(9), conversation_generation: Some(8) };
    let accepted = numbers_accepted(&good);
    let version = numbers_accepted(&AttachmentNumbers { version: Some(2), ..good });
    let provision = numbers_accepted(&AttachmentNumbers { provision_generation: Some(0), ..good });
    let fence = numbers_accepted(&AttachmentNumbers { authority_fence: None, ..good });
    let generation = numbers_accepted(&AttachmentNumbers { conversation_generation: Some(-1), ..good });
    assert(accepted && !version && !provision && !fence && !generation); // checks attachment_numbers_rule with runtime_attachment_client::only_version_one_with_positive_numbers in runtime_attachment::numbers_and_names_of_an_attachment_are_bounded
}

fn a_name_is_short_and_clean() {
    let one = name_accepted(1, true, false);
    let longest = name_accepted(512, true, false);
    let empty = name_accepted(0, true, false);
    let long = name_accepted(513, true, false);
    let spaced = name_accepted(1, false, false);
    let control = name_accepted(1, true, true);
    assert(one && longest && !empty && !long && !spaced && !control); // checks attachment_name_rule with runtime_attachment_client::a_name_is_short_and_clean in runtime_attachment::numbers_and_names_of_an_attachment_are_bounded
}

fn a_key_has_lower_hexadecimal_digits() {
    let good: [u8; 4] = [48, 57, 97, 102];
    let upper: [u8; 4] = [48, 57, 97, 70];
    let accepted = hex_accepted(&good, 4);
    let short = hex_accepted(&good, 5);
    let refused = hex_accepted(&upper, 4);
    proof { assert(!attachment_hex_digit(upper@[3])); }
    assert(accepted && !short && !refused); // checks attachment_hex_rule with runtime_attachment_client::a_key_has_lower_hexadecimal_digits in runtime_attachment::numbers_and_names_of_an_attachment_are_bounded
}

fn a_stream_is_null_or_text() {
    let none = stream_field(StoredStream::Null);
    let text = stream_field(StoredStream::Text("one"));
    let other = stream_field(StoredStream::Other);
    assert(none == Ok::<Option<&str>, ()>(None) && text == Ok::<Option<&str>, ()>(Some("one")) && other is Err); // checks attachment_stream_field_rule with runtime_attachment_client::a_stream_is_null_or_text in runtime_attachment::each_stored_type_is_read_as_its_stream
}

fn a_stream_is_not_nil() {
    let good = stream_accepted(5, true);
    let nil = stream_accepted(0, true);
    let written = stream_accepted(5, false);
    assert(good && !nil && !written); // checks attachment_stream_rule with runtime_attachment_client::a_stream_is_not_nil in runtime_attachment::runtime_attachment_rejects_bad_shape_and_stream
}

fn a_generation_is_not_negative() {
    let zero = stored_generation(Some(0));
    let last = stored_generation(Some(i64::MAX));
    let negative = stored_generation(Some(-1));
    let missing = stored_generation(None);
    assert(zero == Some(0u64) && last == Some(9_223_372_036_854_775_807u64) && negative is None && missing is None); // checks attachment_generation_rule with runtime_attachment_client::a_generation_is_not_negative in runtime_attachment::numbers_and_names_of_an_attachment_are_bounded
}

fn an_attachment_belongs_to_one_boot() {
    let attached = AttachedRuntime { runtime: "one", provision: 6, boot: "two" };
    let bound = BoundRuntime { runtime: "one", provision: Some(6), boot: Some("two") };
    let same = runtime_attached(Some(bound), &attached);
    let none = runtime_attached(None, &attached);
    let runtime = runtime_attached(Some(BoundRuntime { runtime: "three", ..bound }), &attached);
    let provision = runtime_attached(Some(BoundRuntime { provision: Some(7), ..bound }), &attached);
    let old = runtime_attached(Some(BoundRuntime { provision: None, ..bound }), &attached);
    let boot = runtime_attached(Some(BoundRuntime { boot: Some("three"), ..bound }), &attached);
    let unknown = runtime_attached(Some(BoundRuntime { boot: None, ..bound }), &attached);
    proof { names_differ(); }
    assert(same && !none && !runtime && !provision && !old && !boot && !unknown); // checks attachment_runtime_rule with runtime_attachment_client::an_attachment_belongs_to_one_boot in runtime_attachment::an_attachment_belongs_to_its_sandbox_and_agent
}

fn a_live_agent_has_a_runtime() {
    let ready = agent_attached(AgentStatus::Ready, false, false, "one", "one");
    let working = agent_attached(AgentStatus::Working, false, false, "one", "one");
    let waiting = agent_attached(AgentStatus::WaitingApproval, false, false, "one", "one");
    let paused = agent_attached(AgentStatus::Paused, false, false, "one", "one");
    let stopping = agent_attached(AgentStatus::Ready, true, false, "one", "one");
    let deleted = agent_attached(AgentStatus::Ready, false, true, "one", "one");
    let other = agent_attached(AgentStatus::Ready, false, false, "one", "two");
    proof { names_differ(); }
    assert(ready && working && waiting && !paused && !stopping && !deleted && !other); // checks attachment_agent_rule with runtime_attachment_client::a_live_agent_has_a_runtime in runtime_attachment::an_attachment_belongs_to_its_sandbox_and_agent
}

fn an_attachment_serves_the_present_conversation() {
    let same = conversation_attached(Some("one"), Some(8), "one", 8);
    let other = conversation_attached(Some("two"), Some(8), "one", 8);
    let old = conversation_attached(Some("one"), Some(7), "one", 8);
    let missing = conversation_attached(None, Some(8), "one", 8);
    let unnumbered = conversation_attached(Some("one"), None, "one", 8);
    proof { names_differ(); }
    assert(same && !other && !old && !missing && !unnumbered); // checks attachment_conversation_rule with runtime_attachment_client::an_attachment_serves_the_present_conversation in runtime_attachment::an_attachment_belongs_to_its_sandbox_and_agent
}

fn a_startup_names_its_whole_agent() {
    let stored = StartupAgent { agent: "one", owner: "one", created_at: "one", fingerprint: "one", workspace: "one", worktree: "one", sandbox: "one" };
    let same = startup_agent(&stored, &stored);
    let agent = startup_agent(&stored, &StartupAgent { agent: "two", ..stored });
    let owner = startup_agent(&stored, &StartupAgent { owner: "two", ..stored });
    let created = startup_agent(&stored, &StartupAgent { created_at: "two", ..stored });
    let fingerprint = startup_agent(&stored, &StartupAgent { fingerprint: "two", ..stored });
    let workspace = startup_agent(&stored, &StartupAgent { workspace: "two", ..stored });
    let worktree = startup_agent(&stored, &StartupAgent { worktree: "two", ..stored });
    let sandbox = startup_agent(&stored, &StartupAgent { sandbox: "two", ..stored });
    proof { names_differ(); }
    assert(same && !agent && !owner && !created && !fingerprint && !workspace && !worktree && !sandbox); // checks attachment_startup_agent_rule with runtime_attachment_client::a_startup_names_its_whole_agent in runtime_attachment::a_startup_names_its_agent_receiver_and_open
}

fn a_startup_belongs_to_its_receiver() {
    let same = startup_receiver(Some(3), "one", 3, "one");
    let old = startup_receiver(Some(2), "one", 3, "one");
    let missing = startup_receiver(None, "one", 3, "one");
    let other = startup_receiver(Some(3), "two", 3, "one");
    proof { names_differ(); }
    assert(same && !old && !missing && !other); // checks attachment_receiver_rule with runtime_attachment_client::a_startup_belongs_to_its_receiver in runtime_attachment::a_startup_names_its_agent_receiver_and_open
}

fn a_startup_opened_one_conversation() {
    let attached = OpenedConversation { agent: "one", operation: "one", fence: 9, conversation: "one", generation: 8 };
    let same = startup_opened(&attached, &attached);
    let agent = startup_opened(&attached, &OpenedConversation { agent: "two", ..attached });
    let operation = startup_opened(&attached, &OpenedConversation { operation: "two", ..attached });
    let fence = startup_opened(&attached, &OpenedConversation { fence: 8, ..attached });
    let conversation = startup_opened(&attached, &OpenedConversation { conversation: "two", ..attached });
    let generation = startup_opened(&attached, &OpenedConversation { generation: 9, ..attached });
    proof { names_differ(); }
    assert(same && !agent && !operation && !fence && !conversation && !generation); // checks attachment_opened_rule with runtime_attachment_client::a_startup_opened_one_conversation in runtime_attachment::a_startup_names_its_agent_receiver_and_open
}

fn a_settled_startup_has_no_open_lease() {
    let stored = SettledStartup { lease_fence: Some(4), lease_has_operation: false, settled_fence: Some(4), settled_operation: Some("one") };
    let settled = startup_settled(&stored, 4, "one");
    let lease = startup_settled(&SettledStartup { lease_fence: Some(5), ..stored }, 4, "one");
    let open = startup_settled(&SettledStartup { lease_has_operation: true, ..stored }, 4, "one");
    let fence = startup_settled(&SettledStartup { settled_fence: None, ..stored }, 4, "one");
    let other = startup_settled(&stored, 4, "two");
    let missing = startup_settled(&SettledStartup { settled_operation: None, ..stored }, 4, "one");
    proof { names_differ(); }
    assert(settled && !lease && !open && !fence && !other && !missing); // checks attachment_settled_rule with runtime_attachment_client::a_settled_startup_has_no_open_lease in runtime_attachment::a_settled_startup_is_proved_by_its_receipt
}

fn a_receipt_names_its_claim() {
    let claimed = ClaimedStartup { operation: "one", member: "one", epoch: 3, fence: 4, created_at: "one", request: "one" };
    let stored = StartupReceipt { operation: Some("one"), member: Some("one"), epoch: Some(3), fence: Some(4), created_at: Some("one"), request: Some("one") };
    let same = receipt_matches(&stored, &claimed);
    let operation = receipt_matches(&StartupReceipt { operation: Some("two"), ..stored }, &claimed);
    let member = receipt_matches(&StartupReceipt { member: Some("two"), ..stored }, &claimed);
    let epoch = receipt_matches(&StartupReceipt { epoch: Some(4), ..stored }, &claimed);
    let fence = receipt_matches(&StartupReceipt { fence: None, ..stored }, &claimed);
    let created = receipt_matches(&StartupReceipt { created_at: Some("two"), ..stored }, &claimed);
    let request = receipt_matches(&StartupReceipt { request: None, ..stored }, &claimed);
    proof { names_differ(); }
    assert(same && !operation && !member && !epoch && !fence && !created && !request); // checks attachment_receipt_rule with runtime_attachment_client::a_receipt_names_its_claim in runtime_attachment::a_settled_startup_is_proved_by_its_receipt
}

fn an_open_was_sent_to_the_attached_runtime() {
    let expected = OpenTarget { fence: 4, sandbox: "one", generation: 6, boot: "one", home: "one", workspace: Some("one") };
    let same = target_matches(&expected, &expected);
    let fence = target_matches(&OpenTarget { fence: 5, ..expected }, &expected);
    let sandbox = target_matches(&OpenTarget { sandbox: "two", ..expected }, &expected);
    let generation = target_matches(&OpenTarget { generation: 7, ..expected }, &expected);
    let boot = target_matches(&OpenTarget { boot: "two", ..expected }, &expected);
    let home = target_matches(&OpenTarget { home: "two", ..expected }, &expected);
    let workspace = target_matches(&OpenTarget { workspace: Some("two"), ..expected }, &expected);
    let unscoped = target_matches(&OpenTarget { workspace: None, ..expected }, &expected);
    proof { names_differ(); }
    assert(same && !fence && !sandbox && !generation && !boot && !home && !workspace && !unscoped); // checks attachment_target_rule with runtime_attachment_client::an_open_was_sent_to_the_attached_runtime in runtime_attachment::a_settled_startup_is_proved_by_its_receipt
}

fn a_startup_needs_every_part_of_its_proof() {
    let all = RepeatedValues { worktree: true, first_command: true, first_command_hold: true, proof: true };
    let proved = startup_proved(true, true, all);
    let receipt = startup_proved(false, true, all);
    let target = startup_proved(true, false, all);
    let worktree = startup_proved(true, true, RepeatedValues { worktree: false, ..all });
    let command = startup_proved(true, true, RepeatedValues { first_command: false, ..all });
    let hold = startup_proved(true, true, RepeatedValues { first_command_hold: false, ..all });
    let proof_value = startup_proved(true, true, RepeatedValues { proof: false, ..all });
    assert(proved && !receipt && !target && !worktree && !command && !hold && !proof_value); // checks attachment_proved_rule with runtime_attachment_client::a_startup_needs_every_part_of_its_proof in runtime_attachment::a_settled_startup_is_proved_by_its_receipt
}

fn a_workspace_is_ready_in_its_sandbox() {
    let same = workspace_attached(true, "one", "one");
    let waiting = workspace_attached(false, "one", "one");
    let other = workspace_attached(true, "two", "one");
    proof { names_differ(); }
    assert(same && !waiting && !other); // checks attachment_workspace_rule with runtime_attachment_client::a_workspace_is_ready_in_its_sandbox in runtime_attachment::an_attachment_belongs_to_its_sandbox_and_agent
}

fn a_worktree_belongs_to_one_agent() {
    let expected = WorktreeParents { sandbox: "one", workspace: "one", agent: Some("one") };
    let same = worktree_attached(true, &expected, &expected);
    let waiting = worktree_attached(false, &expected, &expected);
    let sandbox = worktree_attached(true, &WorktreeParents { sandbox: "two", ..expected }, &expected);
    let workspace = worktree_attached(true, &WorktreeParents { workspace: "two", ..expected }, &expected);
    let agent = worktree_attached(true, &WorktreeParents { agent: Some("two"), ..expected }, &expected);
    let free = worktree_attached(true, &WorktreeParents { agent: None, ..expected }, &expected);
    proof { names_differ(); }
    assert(same && !waiting && !sandbox && !workspace && !agent && !free); // checks attachment_worktree_rule with runtime_attachment_client::a_worktree_belongs_to_one_agent in runtime_attachment::an_attachment_belongs_to_its_sandbox_and_agent
}

fn a_worktree_keeps_its_proved_place() {
    let same = tree_proved(("one", "two", "three"), ("one", "two", "three"));
    let path = tree_proved(("two", "two", "three"), ("one", "two", "three"));
    let branch = tree_proved(("one", "one", "three"), ("one", "two", "three"));
    let commit = tree_proved(("one", "two", "one"), ("one", "two", "three"));
    proof { names_differ(); }
    assert(same && !path && !branch && !commit); // checks attachment_tree_rule with runtime_attachment_client::a_worktree_keeps_its_proved_place in runtime_attachment::an_attachment_belongs_to_its_sandbox_and_agent
}

fn a_checkpoint_covers_its_generation() {
    let same = output_attached(true, 8, 8, false, 9);
    let reopened = output_attached(true, 8, 8, true, 8);
    let early = output_attached(true, 8, 8, true, 9);
    let old = output_attached(true, 7, 8, false, 1);
    let other = output_attached(false, 8, 8, false, 1);
    assert(same && reopened && !early && !old && !other); // checks attachment_output_rule with runtime_attachment_client::a_checkpoint_covers_its_generation in runtime_attachment::a_checkpoint_gives_only_the_same_stream
}

fn a_pinned_stream_stays() {
    let free = stream_kept(None, 5);
    let same = stream_kept(Some(5), 5);
    let other = stream_kept(Some(6), 5);
    assert(free && same && !other); // checks attachment_pinned_rule with runtime_attachment_client::a_pinned_stream_stays in runtime_attachment::a_checkpoint_gives_only_the_same_stream
}

fn an_attachment_needs_an_active_sandbox() {
    let both = sandbox_attached(true, true);
    let paused = sandbox_attached(false, true);
    let unbound = sandbox_attached(true, false);
    assert(both && !paused && !unbound); // checks attachment_sandbox_rule with runtime_attachment_client::an_attachment_needs_an_active_sandbox in attachment_witness::every_parent_must_agree
}

fn a_startup_proves_the_release_of_its_first_command() {
    let without = first_command_settled(None);
    let released = first_command_settled(Some(true));
    let waiting = first_command_settled(Some(false));
    assert(without && released && !waiting); // checks attachment_release_rule with runtime_attachment_client::a_startup_proves_the_release_of_its_first_command in attachment_witness::a_first_command_needs_a_positive_release
}

fn only_a_current_owner_reads_an_attachment(error: OwnershipError)
    requires !(error is Stale),
{
    let ghost failure = error;
    let unknown = owner_current(None);
    let stale = owner_current(Some(Err(OwnershipError::Stale)));
    let current = owner_current(Some(Ok(())));
    let failed = owner_current(Some(Err(error)));
    assert(unknown == Ok::<bool, OwnershipError>(false) && stale == Ok::<bool, OwnershipError>(false) && current == Ok::<bool, OwnershipError>(true) && failed == Err::<bool, OwnershipError>(failure)); // checks attachment_owner_rule with runtime_attachment_client::only_a_current_owner_reads_an_attachment in attachment_witness::only_a_current_owner_gets_a_witness
}

fn an_attachment_needs_both_names_and_both_keys(boot: &[u8], operation: &[u8])
    requires attachment_hex_rule(boot@, 32, true), attachment_hex_rule(operation@, 64, true),
{
    let all = texts_accepted(true, true, boot, operation);
    let runtime = texts_accepted(false, true, boot, operation);
    let conversation = texts_accepted(true, false, boot, operation);
    let long = texts_accepted(true, true, operation, operation);
    let short = texts_accepted(true, true, boot, boot);
    assert(all && !runtime && !conversation && !long && !short); // checks attachment_texts_rule with runtime_attachment_client::an_attachment_needs_both_names_and_both_keys in runtime_attachment::runtime_attachment_rejects_bad_shape_and_stream
}

fn a_startup_needs_its_agent_its_owner_its_open_and_its_runtime() {
    let agent = StartupAgent { agent: "one", owner: "one", created_at: "one", fingerprint: "one", workspace: "one", worktree: "one", sandbox: "one" };
    let receiver = StartupOwner { epoch: Some(3), member: "one", owner_epoch: 3, owner: "one" };
    let opened = OpenedConversation { agent: "one", operation: "one", fence: 9, conversation: "one", generation: 8 };
    proof { names_differ(); }
    let all = startup_attached(&agent, &agent, &receiver, &opened, &opened, true);
    let other = startup_attached(&agent, &StartupAgent { sandbox: "two", ..agent }, &receiver, &opened, &opened, true);
    let member = startup_attached(&agent, &agent, &StartupOwner { member: "two", ..receiver }, &opened, &opened, true);
    let open = startup_attached(&agent, &agent, &receiver, &opened, &OpenedConversation { fence: 8, ..opened }, true);
    let stopped = startup_attached(&agent, &agent, &receiver, &opened, &opened, false);
    assert(all && !other && !member && !open && !stopped); // checks attachment_startup_rule with runtime_attachment_client::a_startup_needs_its_agent_its_owner_its_open_and_its_runtime in runtime_attachment::a_settled_startup_is_proved_by_its_receipt
}

} // verus!
