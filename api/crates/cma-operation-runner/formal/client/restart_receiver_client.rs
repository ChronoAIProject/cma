use cma_operation_runner::fenced_timeout::{
    control_helper_rules::{comparison_equal, control_comparison}, restart_receiver_rules::*, stop_agent_rules::StopReply,
};
use cma_sandbox_domain::{
    lease::{MajorOpKind, OpExecPhase},
    status::{SandboxStatus, WorkspaceStatus, WorktreeStatus},
};
use vstd::prelude::*;

verus! {

pub fn check_restart_observed_value() {
    let wrong = restart_observed_value::<u8, u8>(Err(7));
    assert(wrong is None); // checks restart_observed_value_rule with restart_receiver_client::check_restart_observed_value in fenced_timeout::restart_receiver::reconnect_preserves_the_reply_conversation
    let reply = restart_observed_value::<u8, u8>(Ok(8));
    assert(reply == Some(8));
}

pub fn check_restart_reconnected() {
    proof { reveal_strlit("original"); reveal_strlit("different"); }
    let different = restart_reconnected("original", Some("different"));
    assert(!different); // checks restart_reconnected_rule with restart_receiver_client::check_restart_reconnected in fenced_timeout::restart_receiver::reconnect_preserves_the_reply_conversation
    let original = restart_reconnected("original", Some("original"));
    assert(original);
    let missing = restart_reconnected("original", None);
    assert(!missing);
}

pub fn check_restart_runtime_read() {
    let busy = restart_runtime_read(
        SandboxStatus::Active, Some(&3u8), WorkspaceStatus::Ready, WorktreeStatus::Ready, Some(&7u8),
    );
    assert(busy is Refuse); // checks restart_runtime_read_rule with restart_receiver_client::check_restart_runtime_read in fenced_timeout::restart_receiver::runtime_and_rollback_require_the_original_parents
    let cached = restart_runtime_read(
        SandboxStatus::Active, None::<&u8>, WorkspaceStatus::Ready, WorktreeStatus::Ready, Some(&7u8),
    );
    assert(cached matches RuntimeRead::Inspect(status) && status == &7u8);
    let fresh = restart_runtime_read(
        SandboxStatus::Active, None::<&u8>, WorkspaceStatus::Ready, WorktreeStatus::Ready, None::<&u8>,
    );
    assert(fresh is Fetch);
}

pub fn check_rollback_runtime() {
    let missing = rollback_runtime("boot", 5, 7, Some((Some("boot"), Some(5))), 7, "home", Some(None));
    assert(missing is Refuse); // checks rollback_runtime_rule with restart_receiver_client::check_rollback_runtime in fenced_timeout::restart_receiver::runtime_and_rollback_require_the_original_parents
    let before = rollback_runtime("boot", 5, 7, Some((Some("boot"), Some(5))), 7, "home", None);
    assert(before is ReadHome);
    let exact = rollback_runtime("boot", 5, 7, Some((Some("boot"), Some(5))), 7, "home", Some(Some("home")));
    assert(exact is Proceed);
}

pub fn check_rollback_stop_reply() {
    let stale = rollback_stop_reply::<u8, u8>(StopReply::StaleFence);
    assert(stale is Stale); // checks rollback_stop_reply_rule with restart_receiver_client::check_rollback_stop_reply in fenced_timeout::restart_receiver::rollback_reply_preserves_stale_timeout_and_exact_evidence
    let timeout = rollback_stop_reply::<u8, u8>(StopReply::TimedOut);
    assert(timeout is WarnTimeout);
    let accepted = rollback_stop_reply::<u8, u8>(StopReply::Accepted(9));
    assert(accepted matches RollbackStopAction::Validate(reply) && reply == 9);
    let failure = rollback_stop_reply::<u8, u8>(StopReply::Failed(8));
    assert(failure matches RollbackStopAction::WarnFailure(error) && error == 8);
}

pub fn check_relay_writer() {
    let writer = || -> (lease: RelayWriter<'static>) ensures
        lease.kind is RestartAgent, lease.phase is Executing, lease.until_ms == 20,
        lease.deadline_ms == 25, lease.operation@ == "op"@, lease.fence == 7, lease.origin == 5,
    {
        RelayWriter {
            kind: MajorOpKind::RestartAgent, phase: OpExecPhase::Executing,
            until_ms: 20, deadline_ms: 25, operation: "op", fence: 7, origin: 5,
        }
    };
    let tied = relay_writer(writer(), RelayPin { operation: "op", fence: 7, origin: 5 }, 7, 20);
    assert(!tied); // checks relay_writer_rule with restart_receiver_client::check_relay_writer in fenced_timeout::restart_receiver::relay_requires_live_writer_attachment_and_original_incarnation
    let live = relay_writer(writer(), RelayPin { operation: "op", fence: 7, origin: 5 }, 7, 19);
    assert(live);
}

pub fn check_relay_attachment() {
    let changed = relay_attachment(&7u8, &8u8,
        |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b) { *a == *b },
        true, Some("tree"), "tree", Some("boot"), Some(5), "boot", 5, Some("id"), "id");
    assert(!changed); // checks relay_attachment_rule with restart_receiver_client::check_relay_attachment in fenced_timeout::restart_receiver::relay_requires_live_writer_attachment_and_original_incarnation
    let record = &7u8;
    let tree = "tree";
    let boot = "boot";
    let id = "id";
    let same = |a: &u8, b: &u8| -> (same: bool)
        ensures same == (*a == *b)
    { *a == *b };
    assert(same.ensures((record, record), true));
    assert(comparison_equal((record, record), same));
    let exact = relay_attachment(record, record, same, true, Some(tree), tree, Some(boot),
        Some(5), boot, 5, Some(id), id);
    assert(exact);
}

pub fn check_relay_predecessor() {
    let refused = relay_predecessor(1);
    assert(refused is Refuse); // checks relay_predecessor_rule with restart_receiver_client::check_relay_predecessor in fenced_timeout::restart_receiver::relay_requires_live_writer_attachment_and_original_incarnation
    let original = relay_predecessor(2);
    assert(original is Original);
    let numbered = relay_predecessor(5);
    assert(numbered matches RelayPredecessor::Numbered(previous) && previous == 4);
}

pub fn check_relay_retained() {
    let unconfirmed = relay_retained(Some((false, &7u8, Some("id"), Some("boot"))), &7u8,
        |a: &u8, b: &u8| -> (same: bool) ensures same == (*a == *b) { *a == *b },
        Some("id"), Some("boot"));
    assert(!unconfirmed); // checks relay_retained_rule with restart_receiver_client::check_relay_retained in fenced_timeout::restart_receiver::relay_requires_live_writer_attachment_and_original_incarnation
    let record = &7u8;
    let id = "id";
    let boot = "boot";
    let same = |a: &u8, b: &u8| -> (same: bool)
        ensures same == (*a == *b)
    { *a == *b };
    assert(same.ensures((record, record), true));
    assert(comparison_equal((record, record), same));
    let exact = relay_retained(Some((true, record, Some(id), Some(boot))), record, same,
        Some(id), Some(boot));
    assert(exact);
}

proof fn relay_attachment_has_one_answer<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    pinned: &'a A, requested: &'a A, equal: F, runtime_matches: bool,
    workspace: Option<&str>, expected_workspace: &str, boot: Option<&str>,
    generation: Option<u64>, source_boot: &str, source_generation: u64,
    resume: Option<&str>, conversation: &str, one: bool, other: bool,
)
    requires
        control_comparison((pinned, requested), equal),
        relay_attachment_rule(pinned, requested, equal, runtime_matches, workspace, expected_workspace,
            boot, generation, source_boot, source_generation, resume, conversation, one),
        relay_attachment_rule(pinned, requested, equal, runtime_matches, workspace, expected_workspace,
            boot, generation, source_boot, source_generation, resume, conversation, other),
    ensures one == other,
{}

proof fn relay_retained_has_one_answer<'a, A, F: FnOnce(&'a A, &'a A) -> bool>(
    observed: Option<(bool, &'a A, Option<&str>, Option<&str>)>, expected: &'a A,
    equal: F, conversation: Option<&str>, boot: Option<&str>, one: bool, other: bool,
)
    requires
        observed matches Some((_, record, _, _)) ==> control_comparison((record, expected), equal),
        relay_retained_rule(observed, expected, equal, conversation, boot, one),
        relay_retained_rule(observed, expected, equal, conversation, boot, other),
    ensures one == other,
{}

}
