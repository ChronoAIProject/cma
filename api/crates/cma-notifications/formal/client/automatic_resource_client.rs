use cma_notifications::triggers::*;
use cma_types::content_digest::order::ordered_entries;
use vstd::prelude::*;

verus! {
fn check_automatic_copy_source() {
    let approval = automatic_copy_source("agent_approval_needed");
    let usage = automatic_copy_source("credit_used_up");
    let other = automatic_copy_source("sandbox_paused");
    assert(approval is Agent && usage is Usage && other is Sandbox); // checks automatic_copy_source_rule with automatic_resource_client::check_automatic_copy_source in automatic_resource_copy_retains_exact_visibility_and_destination
}

fn check_approval_copy_owner() {
    let absent = approval_copy_owned("reader", None);
    let foreign = approval_copy_owned("reader", Some(("owner", false)));
    let deleted = approval_copy_owned("reader", Some(("reader", true)));
    let owned = approval_copy_owned("reader", Some(("reader", false)));
    assert(!absent && !foreign && !deleted && owned); // checks approval_copy_owner_rule with automatic_resource_client::check_approval_copy_owner in automatic_resource_copy_retains_exact_visibility_and_destination
}

fn check_approval_copy_matches() {
    let pending = [Some("other"), None, Some("requested")];
    let reversed = [Some("requested"), Some("other")];
    let late = approval_copy_matches(Some("requested"), &pending);
    let early = approval_copy_matches(Some("requested"), &reversed);
    let absent = approval_copy_matches(Some("missing"), &pending);
    let invalid = approval_copy_matches(None, &pending);
    assert(late && early && !absent && !invalid); // checks approval_copy_matches_rule with automatic_resource_client::check_approval_copy_matches in automatic_resource_copy_retains_exact_visibility_and_destination
}

fn check_sandbox_copy_snapshot() {
    let none = sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", None);
    let foreign = sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", Some(("owner", "paused", Some("v7"))));
    let active = sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", Some(("reader", "active", Some("v7"))));
    let paused = sandbox_copy_snapshot("sandbox_paused", "reader", "sbx", Some(("reader", "paused", Some("v7"))));
    let finished = sandbox_copy_snapshot("sandbox_runtime_update_finished", "reader", "sbx", Some(("reader", "active", Some("v7"))));
    let failed = sandbox_copy_snapshot("sandbox_runtime_update_failed", "reader", "sbx", Some(("reader", "paused", None)));
    let retired = sandbox_copy_snapshot("sandbox_runtime_update_failed", "reader", "sbx", Some(("reader", "retired", Some("v7"))));
    assert(none.is_none() && foreign.is_none() && active.is_none() && (paused matches Some((AutomaticKind::SandboxPaused, RetainedRuntime::Paused { version }, id)) && version@ == "v7"@ && id@ == "sbx"@) && (finished matches Some((AutomaticKind::RuntimeUpdateFinished, RetainedRuntime::Running { version }, id)) && version@ == "v7"@ && id@ == "sbx"@) && (failed matches Some((AutomaticKind::RuntimeUpdateFailed, RetainedRuntime::Unavailable, id)) && id@ == "sbx"@) && retired.is_none()); // checks sandbox_copy_snapshot_rule with automatic_resource_client::check_sandbox_copy_snapshot in automatic_resource_copy_retains_exact_visibility_and_destination
}

fn check_pending_publication_requests() {
    let changes = [
        ApprovalChange::Request("reset-away"), ApprovalChange::Reset,
        ApprovalChange::Request("z"), ApprovalChange::Request("gone"),
        ApprovalChange::Request("a"), ApprovalChange::Request("z"),
        ApprovalChange::Resolved("gone"), ApprovalChange::Other, ApprovalChange::Request("b"),
    ];
    let requests = pending_publication_requests(&changes);
    proof {
        reveal_with_fuel(pending_publication_prefix, 11);
        assert(changes@.len() == 9);
        assert(approval_change_supersedes("reset-away", changes@[1]));
        assert(approval_change_supersedes("z", changes@[5]));
        assert(approval_change_supersedes("gone", changes@[6]));
        assert(!outstanding_publication_request(changes@, 0));
        assert(!outstanding_publication_request(changes@, 2));
        assert(!outstanding_publication_request(changes@, 3));
        assert forall |j: int| 4 < j < changes@.len() implies
            !approval_change_supersedes("a", #[trigger] changes@[j]) by {
            assert(j == 5 || j == 6 || j == 7 || j == 8);
        }
        assert forall |j: int| 5 < j < changes@.len() implies
            !approval_change_supersedes("z", #[trigger] changes@[j]) by {
            assert(j == 6 || j == 7 || j == 8);
        }
        assert(outstanding_publication_request(changes@, 4));
        assert(outstanding_publication_request(changes@, 5));
        assert(outstanding_publication_request(changes@, 8));
        assert(pending_publication_prefix(changes@, 9) =~= seq![("a", 4usize), ("z", 5usize), ("b", 8usize)]);
    }
    assert(requests@.to_multiset() == pending_publication_prefix(changes@, 9).to_multiset() && ordered_entries(requests@)); // checks pending_publication_requests_rule with automatic_resource_client::check_pending_publication_requests in automatic_publication_retains_the_exact_pending_batch
}
}
