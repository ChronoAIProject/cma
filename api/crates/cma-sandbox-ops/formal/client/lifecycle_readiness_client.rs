use cma_sandbox_ops::lifecycle_readiness_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_takeover_retry_rule(attempt: u8, temporary: bool) {
    let delay = lifecycle_takeover_retry(attempt, temporary);
    assert(delay.is_some() ==> temporary && attempt < 2);
    let first = lifecycle_takeover_retry(0, true);
    assert(first == Some(100u64));
    let exhausted = lifecycle_takeover_retry(2, true);
    assert(exhausted.is_none());
    let malformed = lifecycle_takeover_retry(0, false);
    assert(malformed.is_none());
    let second = lifecycle_takeover_retry(1, true);
    assert(second == Some(250u64)); // checks lifecycle_takeover_retry_rule with lifecycle_readiness_client::check_lifecycle_takeover_retry_rule in lifecycle_readiness::lifecycle_takeover_retry_rule
}
pub fn check_lifecycle_readiness_delay_rule(seconds: u64) {
    let delay = lifecycle_readiness_delay(seconds);
    assert(seconds >= 10 ==> delay == 500);
    let fast = lifecycle_readiness_delay(2);
    assert(fast == 25);
    let middle = lifecycle_readiness_delay(3);
    assert(middle == 100); // checks lifecycle_readiness_delay_rule with lifecycle_readiness_client::check_lifecycle_readiness_delay_rule in lifecycle_readiness::lifecycle_readiness_delay_rule
    let slow = lifecycle_readiness_delay(10);
    assert(slow == 500);
}
pub fn check_lifecycle_public_allocation_rule(writer: bool, managed: bool, image: bool) {
    let allowed = lifecycle_public_allocation(writer, managed, image);
    assert(allowed ==> writer && managed && image);
    let accepted = lifecycle_public_allocation(true, true, true);
    assert(accepted);
    let unqualified = lifecycle_public_allocation(true, true, false);
    assert(!unqualified); // checks lifecycle_public_allocation_rule with lifecycle_readiness_client::check_lifecycle_public_allocation_rule in lifecycle_readiness::lifecycle_public_allocation_rule
}
pub fn check_lifecycle_public_initial_rule(message: bool, allocated: bool, enabled: bool) {
    let allowed = lifecycle_public_initial(message, allocated, enabled);
    assert(allowed ==> !allocated && message && enabled);
    let accepted = lifecycle_public_initial(true, false, true);
    assert(accepted);
    let already_allocated = lifecycle_public_initial(true, true, true);
    assert(!already_allocated); // checks lifecycle_public_initial_rule with lifecycle_readiness_client::check_lifecycle_public_initial_rule in lifecycle_readiness::lifecycle_public_initial_rule
}
pub fn check_lifecycle_parent_readiness_rule(active: bool, workspace: Option<bool>) {
    let readiness = lifecycle_parent_readiness(active, workspace);
    assert(readiness is List ==> active && workspace.is_none());
    let exact = lifecycle_parent_readiness(true, Some(true));
    assert(exact is Ready);
    let discover = lifecycle_parent_readiness(true, None);
    assert(discover is List);
    let inactive = lifecycle_parent_readiness(false, Some(true));
    assert(inactive is Pending); // checks lifecycle_parent_readiness_rule with lifecycle_readiness_client::check_lifecycle_parent_readiness_rule in lifecycle_readiness::lifecycle_parent_readiness_rule
}
pub fn check_lifecycle_commit_rule(commit: &[u8]) {
    let valid = lifecycle_commit(commit);
    assert(valid ==> commit@.len() == 40 || commit@.len() == 64);
    let short = &[b'a'];
    let invalid = lifecycle_commit(short);
    assert(!invalid);
    let pin = &[b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A', b'A'];
    let accepted = lifecycle_commit(pin);
    assert(accepted); // checks lifecycle_commit_rule with lifecycle_readiness_client::check_lifecycle_commit_rule in lifecycle_readiness::lifecycle_commit_rule
}

pub fn check_workspace_observation_rule() {
    let recorded = b"sandbox_create_timeout";
    let cold = workspace_observation(true, Some(recorded));
    assert(cold is ColdSandboxTimeout);
    let absent = workspace_observation(true, None);
    assert(absent is WorkspaceFailure);
    let active = workspace_observation(false, Some(recorded));
    assert(active is ObserveParent); // checks workspace_observation_rule with lifecycle_readiness_client::check_workspace_observation_rule in lifecycle_readiness::workspace_and_sandbox_observation_rules
}

pub fn check_sandbox_observation_rule(parent: Option<&str>, requested: &str, terminal: bool) {
    let outcome = sandbox_observation(parent, requested, terminal);
    assert(outcome is Accepted ==> !terminal && (parent.is_none() || parent.unwrap()@ == requested@));
    let exact = sandbox_observation(Some("sandbox"), "sandbox", false);
    assert(exact is Accepted);
    let foreign = sandbox_observation(Some("other"), "sandbox", true);
    assert(foreign is WorkspaceBelongsToAnotherSandbox); // checks sandbox_observation_rule with lifecycle_readiness_client::check_sandbox_observation_rule in lifecycle_readiness::workspace_and_sandbox_observation_rules
    let failed = sandbox_observation(None, "sandbox", true);
    assert(failed is SandboxFailed);
}

pub fn check_first_ready_workspace_rule() {
    let blank = &[false, false];
    let missing = first_ready_workspace(blank);
    assert(missing.is_none());
    let later = &[false, true, true];
    let selected = first_ready_workspace(later);
    assert(selected == Some(1usize)); // checks first_ready_workspace_rule with lifecycle_readiness_client::check_first_ready_workspace_rule in lifecycle_readiness::workspace_and_sandbox_observation_rules
}
}
