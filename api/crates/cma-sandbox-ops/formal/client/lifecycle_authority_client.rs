use cma_sandbox_ops::lifecycle_authority_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_lifecycle_creation_granted_rule(own: bool, create: bool, workspace: bool, sandbox: bool) {
    let allowed = lifecycle_creation_granted(own, create, workspace, sandbox);
    assert(allowed ==> own);
    assert(allowed && !create ==> workspace || sandbox);
    let case_1 = lifecycle_creation_granted(true, false, true, false);
    assert(case_1);
    let case_2 = lifecycle_creation_granted(true, false, false, false);
    assert(!case_2);
    let case_3 = lifecycle_creation_granted(false, true, true, false);
    assert(!case_3); // checks lifecycle_creation_granted_rule with lifecycle_authority_client::check_lifecycle_creation_granted_rule in lifecycle_authority::lifecycle_creation_granted_rule
}
pub fn check_lifecycle_submission_fenced_rule(covered: bool, replay: bool, fence: bool) {
    let allowed = lifecycle_submission_fenced(covered, replay, fence);
    assert(allowed && covered ==> replay || fence);
    let case_1 = lifecycle_submission_fenced(true, false, true);
    assert(case_1);
    let case_2 = lifecycle_submission_fenced(true, true, false);
    assert(case_2);
    let case_3 = lifecycle_submission_fenced(false, false, false);
    assert(case_3);
    let case_4 = lifecycle_submission_fenced(true, false, false);
    assert(!case_4); // checks lifecycle_submission_fenced_rule with lifecycle_authority_client::check_lifecycle_submission_fenced_rule in lifecycle_authority::lifecycle_submission_fenced_rule
}
pub fn check_lifecycle_replay_qualification_rule(
    requested: Option<&str>, operation: &str, wire: Option<(&str, &str)>,
    deployment: &str, digest: &str,
) {
    let qualified = lifecycle_replay_qualification(requested, operation, wire, deployment, digest);
    assert(qualified is Allowed ==> wire.is_some()
        && wire.unwrap().0@ == deployment@ && wire.unwrap().1@ == digest@);
    assert(requested.is_some() && requested.unwrap()@ != operation@ ==> qualified is StaleFence);
    let current = lifecycle_replay_qualification(Some("op"), "op", Some(("v1", "d")), "v1", "d");
    assert(current is Allowed);
    let implicit = lifecycle_replay_qualification(None, "op", Some(("v1", "d")), "v1", "d");
    assert(implicit is Allowed);
    let absent = lifecycle_replay_qualification(None, "op", None, "v1", "d");
    assert(absent is MissingWire);
    let stale = lifecycle_replay_qualification(Some("old"), "op", None, "v1", "d");
    assert(stale is StaleFence); // checks lifecycle_replay_qualification_rule with lifecycle_authority_client::check_lifecycle_replay_qualification_rule in lifecycle_authority::lifecycle_replay_qualification_rule
}
pub fn check_lifecycle_retained_parent_rule(recorded: Option<&str>, observed: &str) {
    let compatible = lifecycle_retained_parent(recorded, observed);
    assert(compatible && recorded.is_some() ==> recorded.unwrap()@ == observed@);
    let missing = lifecycle_retained_parent(None, "s");
    assert(missing);
    let same = lifecycle_retained_parent(Some("s"), "s");
    assert(same);
    let foreign = lifecycle_retained_parent(Some("x"), "s");
    assert(!foreign); // checks lifecycle_retained_parent_rule with lifecycle_authority_client::check_lifecycle_retained_parent_rule in lifecycle_authority::lifecycle_retained_parent_rule
}
pub fn check_lifecycle_contextual_replay_rule(context: bool, actor: Option<Option<&str>>, caller: &str) {
    let admission = lifecycle_contextual_replay(context, actor, caller);
    assert(admission is NoParent <==> !context);
    assert(admission is ObserveParent && actor.is_some() ==> actor.unwrap().is_some() && actor.unwrap().unwrap()@ == caller@); // checks lifecycle_contextual_replay_rule with lifecycle_authority_client::check_lifecycle_contextual_replay_rule in lifecycle_authority::lifecycle_contextual_replay_rule
    let ordinary = lifecycle_contextual_replay(true, Some(Some("owner")), "owner");
    assert(ordinary is ObserveParent);
    let unrelated = lifecycle_contextual_replay(false, Some(None), "owner");
    assert(unrelated is NoParent);
    let delegated = lifecycle_contextual_replay(true, Some(None), "owner");
    assert(delegated is Forbidden);
}
pub fn check_lifecycle_takeover_eligible_rule(shard: Option<u16>, assigned: &[u16], rank_zero: bool, holder: &str, live: &[String]) {
    let eligible = lifecycle_takeover_eligible(shard, assigned, rank_zero, holder, live);
    assert(eligible && shard.is_none() ==> rank_zero);
    assert(eligible ==> forall|i: int| 0 <= i < live@.len() ==> live@[i]@ != holder@);
    let assigned = &[4u16];
    let live = &[];
    let no_holder = lifecycle_takeover_eligible(Some(4), assigned, false, "old", live);
    assert(no_holder);
    let rank_only = lifecycle_takeover_eligible(None, assigned, true, "old", live);
    assert(rank_only);
    let foreign = lifecycle_takeover_eligible(Some(9), assigned, true, "old", live);
    assert(!foreign); // checks lifecycle_takeover_eligible_rule with lifecycle_authority_client::check_lifecycle_takeover_eligible_rule in lifecycle_authority::lifecycle_takeover_eligible_rule
}
pub fn check_lifecycle_cancellation_settled_rule(status: &str, sandbox: Option<&str>, agent: Option<&str>) {
    let settled = lifecycle_cancellation_settled(status, sandbox, agent);
    let case_1 = lifecycle_cancellation_settled("failed", None, None);
    assert(case_1);
    let case_2 = lifecycle_cancellation_settled("failed", None, Some("agent"));
    assert(!case_2); // checks lifecycle_cancellation_settled_rule with lifecycle_authority_client::check_lifecycle_cancellation_settled_rule in lifecycle_authority::lifecycle_cancellation_settled_rule
    let case_3 = lifecycle_cancellation_settled("ready", None, None);
    assert(!case_3);
    let case_4 = lifecycle_cancellation_settled("failed", Some("sandbox"), None);
    assert(!case_4);
    assert(settled <==> (status@ == "failed"@ && sandbox.is_none() && agent.is_none()));
}
pub fn check_lifecycle_terminal_state_rule(limit: bool, error: bool, agent: bool) {
    let state = lifecycle_terminal_state(limit, error, agent);
    assert(state is Ready ==> !limit && !error && agent);
    let case_1 = lifecycle_terminal_state(false, false, true);
    assert(case_1 is Ready);
    let case_2 = lifecycle_terminal_state(true, true, true);
    assert(case_2 is Limit); // checks lifecycle_terminal_state_rule with lifecycle_authority_client::check_lifecycle_terminal_state_rule in lifecycle_authority::lifecycle_terminal_state_rule
    let case_3 = lifecycle_terminal_state(false, true, true);
    assert(case_3 is Conflict);
    let case_4 = lifecycle_terminal_state(false, false, false);
    assert(case_4 is Incomplete);
}
pub fn check_lifecycle_repository_setup_allowed_rule(selected: bool, managed: bool, parent: bool) {
    let allowed = lifecycle_repository_setup_allowed(selected, managed, parent);
    assert(allowed && selected ==> managed && !parent);
    let case_1 = lifecycle_repository_setup_allowed(false, false, true);
    assert(case_1);
    let case_2 = lifecycle_repository_setup_allowed(true, true, false);
    assert(case_2);
    let case_3 = lifecycle_repository_setup_allowed(true, true, true);
    assert(!case_3); // checks lifecycle_repository_setup_allowed_rule with lifecycle_authority_client::check_lifecycle_repository_setup_allowed_rule in lifecycle_authority::lifecycle_repository_setup_allowed_rule
    let case_4 = lifecycle_repository_setup_allowed(true, false, false);
    assert(!case_4);
}
pub fn check_lifecycle_pin_image_rule(canary: bool, explicit: bool, desktop: bool, machine: bool) {
    let pin = lifecycle_pin_image(canary, explicit, desktop, machine);
    assert(!pin ==> !canary && !explicit && !desktop && !machine);
    let case_1 = lifecycle_pin_image(false, false, false, false);
    assert(!case_1);
    let case_2 = lifecycle_pin_image(true, false, false, false);
    assert(case_2);
    let case_3 = lifecycle_pin_image(false, false, true, false);
    assert(case_3);
    let case_4 = lifecycle_pin_image(false, false, false, true);
    assert(case_4); // checks lifecycle_pin_image_rule with lifecycle_authority_client::check_lifecycle_pin_image_rule in lifecycle_authority::lifecycle_pin_image_rule
    let case_5 = lifecycle_pin_image(false, true, false, false);
    assert(case_5);
}
pub fn check_lifecycle_add_github_scope_rule(public_repository: bool, repository_work: bool, present: bool) {
    let add = lifecycle_add_github_scope(public_repository, repository_work, present);
    assert(add ==> repository_work && !public_repository && !present);
    let case_1 = lifecycle_add_github_scope(false, true, false);
    assert(case_1);
    let case_2 = lifecycle_add_github_scope(true, true, false);
    assert(!case_2); // checks lifecycle_add_github_scope_rule with lifecycle_authority_client::check_lifecycle_add_github_scope_rule in lifecycle_authority::lifecycle_add_github_scope_rule
    let case_3 = lifecycle_add_github_scope(false, true, true);
    assert(!case_3);
    let case_4 = lifecycle_add_github_scope(false, false, false);
    assert(!case_4);
}

pub fn check_lifecycle_contextual_parent_rule(
    workspace: Option<&str>, sandbox: Option<&str>, actor: Option<Option<&str>>, caller: &str,
) {
    let selected = lifecycle_contextual_parent(workspace, sandbox, actor, caller);
    assert(selected is Sandbox ==> workspace.is_none() && sandbox.is_some());
    let direct = lifecycle_contextual_parent(None, Some("sandbox"), None, "owner");
    assert(match direct { ContextualParent::Sandbox(id) => id@ == "sandbox"@, _ => false });
    let ignored = lifecycle_contextual_parent(None, None, Some(None), "owner");
    assert(ignored is NoParent);
    let delegated = lifecycle_contextual_parent(Some("workspace"), None, Some(None), "owner");
    assert(delegated is Forbidden);
    let both = lifecycle_contextual_parent(Some("workspace"), Some("sandbox"), Some(Some("owner")), "owner");
    assert(match both { ContextualParent::Workspace(id) => id@ == "workspace"@, _ => false }); // checks lifecycle_contextual_parent_rule with lifecycle_authority_client::check_lifecycle_contextual_parent_rule in lifecycle_authority::lifecycle_contextual_parent_rule
}

pub fn check_lifecycle_replay_sandbox_access_rule<E>(error: E) {
    let allowed = lifecycle_replay_sandbox_access::<E>(ReplaySandboxRead::Accessible);
    assert(allowed is Ok);
    let missing = lifecycle_replay_sandbox_access::<E>(ReplaySandboxRead::Missing);
    assert(missing matches Err(ReplaySandboxRefusal::Forbidden)); // checks lifecycle_replay_sandbox_access_rule with lifecycle_authority_client::check_lifecycle_replay_sandbox_access_rule in lifecycle_authority::contextual_replay_reads_only_the_admitted_parent
    let ghost supplied = error;
    let failed = lifecycle_replay_sandbox_access(ReplaySandboxRead::Failed(error));
    assert(failed == Err(ReplaySandboxRefusal::Service(supplied)));
}
}
