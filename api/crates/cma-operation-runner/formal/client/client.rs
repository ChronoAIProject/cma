use cma_operation_runner::claim::*;
use cma_operation_runner::discovery::*;
use cma_operation_runner::transaction::*;
use cma_sandbox_domain::placement::{buckets_sorted, WorkScope};
use cma_operation_runner::memory_effect::*;
use cma_operation_runner::memory_write::*;
use cma_operation_runner::writer::*;
use cma_sandbox_domain::lease::{budget_seconds_for_kind, lease_facts, ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus};
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

include!("receiver_client.rs");

#[path = "pause_client.rs"]
mod pause_client;

#[path = "create_prepared_client.rs"]
mod create_prepared_client;

#[path = "prepared_create_store_client.rs"]
mod prepared_create_store_client;

#[path = "provision_capture_prefix_client.rs"]
mod provision_capture_prefix_client;

#[path = "provision_sandbox_client.rs"]
mod provision_sandbox_client;

#[path = "retire_sandbox_client.rs"]
mod retire_sandbox_client;

#[path = "delete_agent_client.rs"]
mod delete_agent_client;

#[path = "turn_client.rs"]
mod turn_client;

#[path = "create_terminal_store_client.rs"]
mod create_terminal_store_client;

#[path = "start_agent_rules_client.rs"]
mod start_agent_rules_client;

#[path = "remove_workspace_client.rs"]
mod remove_workspace_client;

#[path = "provision_store_client.rs"]
mod provision_store_client;

#[path = "stop_agent_client.rs"]
mod stop_agent_client;

#[path = "stop_local_client.rs"]
mod stop_local_client;

#[path = "stop_settlement_client.rs"]
mod stop_settlement_client;

#[path = "restart_agent_client.rs"]
mod restart_agent_client;

#[path = "restart_custody_client.rs"]
mod restart_custody_client;

#[path = "image_update_client.rs"]
mod image_update_client;

#[path = "turn_claim_client.rs"]
mod turn_claim_client;

#[path = "startup_rollback_rules_client.rs"]
mod startup_rollback_rules_client;

#[path = "restart_dispatch_client.rs"]
mod restart_dispatch_client;

#[path = "create_home_store_client.rs"]
mod create_home_store_client;

#[path = "restart_rollback_client.rs"]
mod restart_rollback_client;

#[path = "restart_credit_client.rs"]
mod restart_credit_client;

#[path = "revive_client.rs"]
mod revive_client;

#[path = "revive_replay_client.rs"]
mod revive_replay_client;
mod revive_caller_client;
mod revive_request_client;
mod revive_home_client;
mod revive_execution_credentials_client;
mod revive_active_plan_client;
mod revive_paused_plan_client;
include!("routing_client.rs");

verus! {

pub fn check_workspace_probe(observation: WorkspaceProbe) {
    let present = WorkspaceProbe {
        operation_present: true,
        preparing: true,
        resolved_commit_present: false,
        prepare_recovery_present: false,
        attempts: 0,
        custody: ProbeCustody::Mongo { staged_work_fence: 1, binding_matches: Some(false) },
    };
    let mismatched = workspace_probe(present);
    assert(mismatched is Decline); // checks workspace_probe_result with check_workspace_probe in probe_checks_first_preparation_and_binding_before_decode

    let undecoded = workspace_probe(WorkspaceProbe {
        custody: ProbeCustody::Mongo { staged_work_fence: 7, binding_matches: None },
        ..present
    });
    assert(undecoded is Decode);
    let absent = workspace_probe(WorkspaceProbe {
        operation_present: false,
        custody: ProbeCustody::Memory { work_lease_present: false, next_work_fence: 1 },
        ..present
    });
    assert(absent is Start);
    let chosen = workspace_probe(observation);
    let ghost eligible_first = observation.preparing && observation.attempts == 0
        && !observation.resolved_commit_present && !observation.prepare_recovery_present;
    let ghost (unclaimed, aligned) = match observation.custody {
        ProbeCustody::Memory { work_lease_present, next_work_fence } => (!work_lease_present && next_work_fence == 1, true),
        ProbeCustody::Mongo { staged_work_fence, binding_matches } =>
            (staged_work_fence == 1 && binding_matches is None, binding_matches is None || binding_matches == Some(true)),
    };
    assert((chosen is Start) == (!observation.operation_present && eligible_first && unclaimed));
    assert((chosen is Decode) == (observation.operation_present && aligned));
    assert((chosen is Decline) == !(chosen is Start || chosen is Decode));
}

pub fn check_workspace_claim(observation: WorkspaceClaim<'_>) {
    let input = WorkspaceClaim {
        expected_kind: true,
        incumbent_holder: "workspace-admission",
        requesting_holder: "worker",
        lease_until_ms: 7000,
        now_ms: 7000,
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: true, deadline_at_ms: 187000, budget_ms: 180000,
        },
    };
    proof {
        reveal_strlit("workspace-admission");
        reveal_strlit("worker");
    }
    let present_origin = workspace_claim(input);
    assert(present_origin is Decline); // checks workspace_claim_result with check_workspace_claim in claim_checks_store_policy_and_canonical_admission

    let admitted = workspace_claim(WorkspaceClaim {
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: false, deadline_at_ms: 187000, budget_ms: 180000,
        },
        ..input
    });
    assert(admitted is Transfer);
    let live_same = WorkspaceClaim { now_ms: 6999, requesting_holder: input.incumbent_holder, ..input };
    let memory = workspace_claim(WorkspaceClaim { custody: ClaimCustody::Memory, ..live_same });
    assert(memory is Resume);
    let mongo = workspace_claim(WorkspaceClaim { custody: ClaimCustody::MongoBound, ..live_same });
    assert(mongo is Decline);
    let overflow = workspace_claim(WorkspaceClaim {
        lease_until_ms: i64::MIN,
        custody: ClaimCustody::MongoUnbound {
            executing: true, admitted_fence_present: false, deadline_at_ms: i64::MAX, budget_ms: 180000,
        },
        ..input
    });
    assert(overflow is Decline);
    let result = workspace_claim(observation);
    let ghost admission = match observation.custody {
        ClaimCustody::MongoUnbound { executing, admitted_fence_present, deadline_at_ms, budget_ms } =>
            executing && !admitted_fence_present && observation.incumbent_holder@ == "workspace-admission"@
                && deadline_at_ms as int - observation.lease_until_ms as int == budget_ms as int,
        _ => true,
    };
    let ghost eligible = observation.expected_kind && admission;
    let ghost expired = observation.now_ms >= observation.lease_until_ms;
    let ghost same = observation.incumbent_holder@ == observation.requesting_holder@;
    assert((result is Reacquire) == (eligible && expired && same));
    assert((result is Transfer) == (eligible && expired && !same));
    assert((result is Resume) == (eligible && !expired && same && observation.custody is Memory));
    assert((result is Decline) == !(result is Reacquire || result is Transfer || result is Resume));
}


pub fn check_parent(parent: ParentSnapshot<'_>) {
    proof { reveal_strlit("owner"); reveal_strlit("different-owner"); }
    let denied = parent_allows_claim(ParentSnapshot {
        parent_owner: "owner", workspace_owner: "different-owner", create_owns_workspace: false, archive_pending: false,
        capturing: false, deferred: false, bootstrap_ready: false, status: SandboxStatus::Active,
    });
    assert(!denied); // checks parent_result with check_parent in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
    let allowed = parent_allows_claim(ParentSnapshot {
        parent_owner: "owner", workspace_owner: "owner", create_owns_workspace: false, archive_pending: false,
        capturing: false, deferred: false, bootstrap_ready: false, status: SandboxStatus::Active,
    });
    assert(allowed);

    let ghost observed = parent;
    let result = parent_allows_claim(parent);
    assert(result == (observed.parent_owner@ == observed.workspace_owner@ && !observed.create_owns_workspace && !observed.archive_pending
        && !observed.capturing && !(observed.status is Rotating) && !(observed.status is Reviving)
        && (!observed.deferred || observed.bootstrap_ready)));
}

pub fn check_binding(present: bool, projection: Option<bool>) {
    let refused = binding(true, None);
    assert(refused == Some(false)); // checks binding_result with check_binding in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
    let accepted = binding(true, Some(true));
    assert(accepted == Some(true));
    let result = binding(present, projection);
    assert(result == if present { Some(projection == Some(true)) } else { None });
}

pub fn check_applied(selected: u64, returned: Option<u64>) {
    let refused = applied(2, Some(1));
    assert(!refused); // checks applied_result with check_applied in writer::write_results_preserve_errors_and_both_expiries
    let accepted = applied(2, Some(2));
    assert(accepted);
    let result = applied(selected, returned);
    assert(result == (returned == Some(selected)));
}

pub fn check_grant(commit: Commit<u8>) {
    let unknown = grant(Commit::Unknown(41u8));
    assert(unknown == Grant::Unavailable(41u8)); // checks grant_result with check_grant in writer::write_results_preserve_errors_and_both_expiries
    let committed = grant(Commit::<u8>::Committed);
    assert(committed is Granted);
    let retry = grant(Commit::<u8>::Retry);
    assert(retry is Declined);

    let ghost observed = commit;
    let result = grant(commit);
    assert((result is Granted) == (observed is Committed));
    assert((result is Declined) == (observed is Retry));
    assert(match observed {
        Commit::Failed(error) | Commit::Unknown(error) => result == Grant::Unavailable(error),
        _ => true,
    });
}

pub fn check_page(limit: u16, maximum: u16, scope: &WorkScope<'_>, cursor: Option<u64>, protocol: u32) {
    let empty = WorkScope { member_instance_id: "m", placement_revision: 7, protocol: 2, buckets: &[] };
    let invalid = page(200, 200, &empty, Some(6), 1);
    assert(invalid is Invalid); // checks page_result with check_page in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
    let no_buckets = page(200, 200, &empty, Some(7), 2);
    assert(no_buckets is Empty);
    let conflict = page(200, 200, &empty, None, 1);
    assert(conflict is Conflict);
    let first = WorkScope { member_instance_id: "m", placement_revision: 7, protocol: 2, buckets: &[0u16] };
    let read = page(1, 200, &first, None, 2);
    assert(read is Read);
    let result = page(limit, maximum, scope, cursor, protocol);
    let ghost invalid_request = limit == 0 || limit > maximum || (cursor is Some && cursor != Some(scope.placement_revision));
    let ghost current = scope.protocol == protocol;
    let ghost empty_scope = scope.buckets@.len() == 0;
    assert((result is Invalid) == invalid_request);
    assert((result is Conflict) == (!invalid_request && !current));
    assert((result is Empty) == (!invalid_request && current && empty_scope));
    assert((result is Read) == (!invalid_request && current && !empty_scope));
}

pub fn check_continuation(len: usize, limit: u16) {
    let full = continuation(200, 200);
    assert(full); // checks continuation_result with check_continuation in writer::parent_page_and_binding_checks_refuse_before_a_write_or_decode
    let empty = continuation(0, 0);
    assert(!empty);
    let partial = continuation(199, 200);
    assert(!partial);
    let result = continuation(len, limit);
    assert(result == (len != 0 && len as int == limit as int));
}

pub fn check_live(lease: &ActiveOpLease, content: bool, status: WorkspaceStatus,
    work_until: Option<i64>, holder: &str, now: i64)
{
    let refused = live(false, WorkspaceStatus::Preparing, Some(7), "member", lease, 0);
    assert(!refused); // checks live_result with check_live in writer::publication_uses_current_write_authority_but_permits_renewal
    let result = live(content, status, work_until, holder, lease, now);
    let ghost numbered = lease_facts(lease);
    let ghost work_fresh = match work_until { Some(until) => until > now, None => false };
    let ghost matching_kind = (status is Preparing && numbered.1 is CreateWorkspace)
        || (status is Removing && numbered.1 is RemoveWorkspace);
    assert(result == (content && work_fresh && numbered.5 > now && holder@ == numbered.4 && matching_kind));
}

pub fn check_authority(current: &ActiveOpLease, supplied: &ActiveOpLease, origin: u64) {
    let result = authority(current, supplied, origin);
    let ghost observed = lease_facts(current);
    let ghost requested = lease_facts(supplied);
    let ghost observed_origin = match observed.3 { Some(fence) => fence, None => observed.2 };
    let ghost requested_origin = match requested.3 { Some(fence) => fence, None => requested.2 };
    assert(result == (observed.0 == requested.0 && observed.1 == requested.1 && observed.2 == requested.2 // checks authority_result with check_authority in writer::publication_uses_current_write_authority_but_permits_renewal
        && observed.4 == requested.4 && observed.6 == requested.6 && observed.7 == requested.7
        && origin == observed_origin && origin == requested_origin));
}

pub fn check_creation(id: String, member: String, next: String)
    requires id@.len() > 0, member@.len() > 0, next@.len() > 0, member@ != next@
{
    let original = ActiveOpLease::successor(None, id, MajorOpKind::CreateWorkspace, member, 1000);
    assert(original is Some);
    if let Some(lease) = original {
        let result = plan_creation(
            CreationSnapshot::Existing { lease: &lease, custody: ObservedCustody::Mongo { binding_matches: Some(true), origin_key_present: false } },
            ClaimRequest { holder: next, now_ms: 6000 },
        );
        assert(result is Replace); // checks creation_result with check_creation in writer::creation_keeps_original_identity_on_transfer_and_uses_exact_live_policy
        if let LeasePlan::Replace(taken) = result {
            assert(lease_facts(&taken).2 == 2 && lease_facts(&taken).3 == Some(1u64));
            assert(lease_facts(&taken).6 == 181000);
        }
    }
}

pub fn check_removal(lease: &ActiveOpLease, successor_id: String, holder: String, now_ms: i64)
    requires lease_facts(lease).1 is RemoveWorkspace
{
    let result = plan_removal(
        RemovalSnapshot {
            workspace_status: WorkspaceStatus::Removing,
            lease, custody: ObservedCustody::Mongo { binding_matches: Some(true), origin_key_present: false },
            target_present: true, valid_removal: true, successor_id,
        },
        ClaimRequest { holder, now_ms },
    );
    assert(!(result is Restart)); // checks removal_result with check_removal in writer::removal_restart_changes_origin_only_when_no_target_was_pinned
}

pub fn check_revision(previous: u64) {
    let absent = next_revision(u64::MAX);
    assert(absent is None); // checks revision_result with check_revision in writer::write_results_preserve_errors_and_both_expiries
    let next = next_revision(9);
    assert(next == Some(10u64));
    let result = next_revision(previous);
    assert((result is Some) == (previous < u64::MAX));
    assert(result is Some ==> result->Some_0 as int == previous as int + 1);
}

pub fn check_publication_parent(actual: PublicationParent<'_>, supplied: PublicationParent<'_>) {
    let refused = publication_parent_matches(
        PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 1, lease: None },
        PublicationParent { revision: 7, status: SandboxStatus::Active, key_generation: 2, lease: None },
    );
    assert(!refused); // checks publication_parent_result with check_publication_parent in writer::publication_uses_current_write_authority_but_permits_renewal
    let ghost left = actual;
    let ghost right = supplied;
    let result = publication_parent_matches(actual, supplied);
    let ghost same_lease = match (left.lease, right.lease) {
        (None, None) => true,
        (Some(a), Some(b)) => lease_facts(a) == lease_facts(b),
        _ => false,
    };
    assert(result == (left.revision == right.revision && left.status == right.status
        && left.key_generation == right.key_generation && same_lease));
}

pub fn check_publication_target(pinned: Option<PublicationTarget<'_>>, selected: PublicationTarget<'_>) {
    let refused = publication_target_matches(
        Some(PublicationTarget { runtime: "runtime", generation: 1, boot: "boot", home: "home" }),
        PublicationTarget { runtime: "runtime", generation: 2, boot: "boot", home: "home" },
    );
    assert(!refused); // checks publication_target_result with check_publication_target in writer::publication_uses_current_write_authority_but_permits_renewal
    let ghost before = pinned;
    let ghost current = selected;
    let result = publication_target_matches(pinned, selected);
    assert(result == match before {
        Some(target) => target.runtime@ == current.runtime@ && target.generation == current.generation
            && target.boot@ == current.boot@ && target.home@ == current.home@,
        None => false,
    });
}

pub fn check_numbered_binding(lease: &ActiveOpLease, work_fence: u64) {
    let result = numbered_binding(work_fence, lease);
    let ghost actual = lease_facts(lease);
    assert(result.work_fence == work_fence && result.write_fence == actual.2); // checks numbered_binding_result with check_numbered_binding in writer::write_results_preserve_errors_and_both_expiries
    assert(result.origin == match actual.3 { Some(first) => first, None => actual.2 });
}
pub fn check_expiry_choice(before: &[u8], numbered_due: &[u8]) {
    let requested = [2u8, 4u8];
    let numbered = [2u8, 3u8];
    let result = numbered_expiry_first(&requested, &numbered);
    assert(result); // checks expiry_choice_result with check_expiry_choice in writer::write_results_preserve_errors_and_both_expiries
    let chosen = numbered_expiry_first(before, numbered_due);
    assert(chosen == lexically_before(numbered_due@, before@));
    let equal = numbered_expiry_first(&requested, &requested);
    assert(!equal);
}

pub fn check_expiry(requested: String, numbered: String) {
    let ghost before = requested@;
    let ghost admitted = numbered@;
    let result = cap_expiry(requested, numbered);
    assert(result@ == if lexically_before(encode_utf8(admitted), encode_utf8(before)) { admitted } else { before }); // checks expiry_result with check_expiry in writer::write_results_preserve_errors_and_both_expiries
}

pub fn check_paired(lease: &ActiveOpLease, fence: u64, requested: String, numbered: String) {
    let ghost before = requested@;
    let ghost admitted = numbered@;
    let result = paired_write(lease, fence, requested, numbered);
    let ghost earliest = if lexically_before(encode_utf8(admitted), encode_utf8(before)) { admitted } else { before };
    assert(result.numbered == lease && result.binding.work_fence == fence && result.ordinary_expiry@ == earliest); // checks paired_result with check_paired in writer::write_results_preserve_errors_and_both_expiries
    let ghost actual = lease_facts(lease);
    assert(result.binding.write_fence == actual.2);
    assert(result.binding.origin == match actual.3 { Some(first) => first, None => actual.2 });
}

pub fn check_observed_action(lease: &ActiveOpLease, kind: MajorOpKind, custody: ObservedCustody, request: &ClaimRequest) {
    let result = observed_action(lease, kind, custody, request);
    let ghost actual = lease_facts(lease);
    let ghost unbound_allowed = match custody {
        ObservedCustody::Mongo { binding_matches: None, origin_key_present } =>
            actual.4 == "workspace-admission"@ && actual.7 is Executing && !origin_key_present
                && actual.6 as int - actual.5 as int == 1_000 * budget_seconds_for_kind(kind),
        ObservedCustody::Mongo { binding_matches: Some(ok), .. } => ok,
        ObservedCustody::Memory => true,
    };
    let ghost eligible = actual.1 == kind && unbound_allowed;
    let ghost expired = request.now_ms >= actual.5;
    let ghost same = actual.4 == request.holder@;
    assert((result is Decline) == (!eligible || !(expired || (same && custody is Memory)))); // checks observed_action_result with check_observed_action in writer::creation_keeps_original_identity_on_transfer_and_uses_exact_live_policy
    assert((result is Resume) == (eligible && !expired && same && custody is Memory));
    assert((result is Reacquire) == (eligible && expired && same));
    assert((result is Transfer) == (eligible && expired && !same));
}

pub fn check_schedule(schedule: WorkSchedule<'_>, now: &str) {
    let ghost ordinary = schedule;
    let result = due(schedule, now);
    assert(result == ((ordinary.status is Preparing || ordinary.status is Removing) // checks due_result with check_schedule in writer::ordinary_claim_checks_due_work_before_the_fence_limit
        && !lexically_before(encode_utf8(now@), encode_utf8(ordinary.ready_at@))
        && match ordinary.lease_until {
            Some(expiry) => !lexically_before(encode_utf8(now@), encode_utf8(expiry@)),
            None => true,
        }));
    let ready = due(WorkSchedule { status: WorkspaceStatus::Preparing, ready_at: "now", lease_until: Some("now") }, "now");
    assert(ready);
}

pub fn check_ordinary(fence: u64, holder: &str, now: &str, expires: &str) {
    proof { reveal_strlit(""); }
    let invalid = ordinary_write(u64::MAX, "", "1", "2");
    assert(invalid is InvalidLease); // checks ordinary_result with check_ordinary in writer::ordinary_claim_checks_due_work_before_the_fence_limit
    let result = ordinary_write(fence, holder, now, expires);
    let ghost nonblank = exists |i: int| 0 <= i < holder@.len() && !(#[trigger] holder@[i]).is_whitespace();
    let ghost valid = nonblank && lexically_before(encode_utf8(now@), encode_utf8(expires@));
    assert((result is InvalidLease) == !valid);
    assert((result is Exhausted) == (valid && fence == u64::MAX));
    assert(match result {
        OrdinaryWrite::Install { fence: retained, next_fence } =>
            retained == fence && next_fence as int == fence as int + 1,
        _ => true,
    });
}

pub fn check_initial_effect(lease: ActiveOpLease) {
    let ghost input = lease;
    let effect = initial_memory_effect::<u8, u8, u8, u8>(lease);
    assert(effect.lease == input && effect.originating_fence == lease_facts(&input).2); // checks initial_effect_result with check_initial_effect in writer::memory_effect_keeps_all_retained_evidence_across_custody_changes
    assert(effect.discarded_initialization is None && effect.target is None);
    assert(effect.agents@.len() == 0 && effect.worktrees@.len() == 0);
    assert(effect.directory_removal is None);
}

pub fn check_discard_effect(effect: &WorkspaceEffect<u8, u8, u8, u8>) {
    let discarded = initialization_discarded(effect);
    let ghost observed = lease_facts(&effect.lease);
    assert(discarded == (observed.1 is CreateWorkspace && match effect.discarded_initialization { // checks discard_result with check_discard_effect in writer::memory_effect_keeps_all_retained_evidence_across_custody_changes
        Some((id, fence)) => (id@, fence) == (observed.0, observed.2),
        None => false,
    }));
}

pub fn check_effect_frame(prior: WorkspaceEffect<u8, u8, u8, u8>, lease: ActiveOpLease) {
    let ghost old = prior;
    let ghost new_lease = lease;
    let result = apply_memory_effect(Some(prior), LeasePlan::Replace(lease));
    assert(match result { Ok(Some(next)) => next.target == old.target // checks apply_effect_result with check_effect_frame in writer::memory_effect_keeps_all_retained_evidence_across_custody_changes
        && next.discarded_initialization == old.discarded_initialization
        && next.agents@ == old.agents@ && next.worktrees@ == old.worktrees@
        && next.directory_removal == old.directory_removal
        && next.lease == new_lease && next.originating_fence == old.originating_fence, _ => false });
}

pub fn check_restart_frame(prior: WorkspaceEffect<u8, u8, u8, u8>, lease: ActiveOpLease) {
    let ghost old = prior;
    let ghost new_lease = lease;
    let result = apply_memory_effect(Some(prior), LeasePlan::Restart(lease));
    assert(match result { Ok(Some(next)) => next.lease == new_lease
        && next.originating_fence == lease_facts(&new_lease).2
        && next.discarded_initialization == old.discarded_initialization
        && next.target == old.target && next.agents@ == old.agents@ && next.worktrees@ == old.worktrees@
        && next.directory_removal == old.directory_removal, _ => false });
}

pub fn check_concrete_effect(id: String, owner: String, retained_id: String)
    requires id@ == "create-command"@, owner@ == "worker"@, retained_id@ == id@,
{
    proof {
        reveal_strlit("create-command");
        reveal_strlit("worker");
    }
    let admitted = ActiveOpLease::successor(None, id, MajorOpKind::CreateWorkspace, owner, 1000);
    assert(admitted is Some);
    let Some(lease) = admitted else { return; };
    let mut effect = initial_memory_effect::<u8, u8, u8, u8>(lease);
    assert(effect.originating_fence == 1 && lease_facts(&effect.lease).2 == 1);
    assert(effect.target is None && effect.discarded_initialization is None
        && effect.agents@.len() == 0 && effect.worktrees@.len() == 0 && effect.directory_removal is None);
    let absent = initialization_discarded(&effect);
    assert(!absent);
    effect.discarded_initialization = Some((retained_id, 1));
    let current = initialization_discarded(&effect);
    assert(current);
    effect.target = Some(23u8);
    effect.agents.push(31u8);
    effect.worktrees.push(41u8);
    effect.directory_removal = Some(47u8);
    let result = apply_memory_effect(Some(effect), LeasePlan::Resume);
    assert(match result {
        Ok(Some(kept)) => kept.originating_fence == 1 && kept.target == Some(23u8)
            && kept.agents@ == seq![31u8] && kept.worktrees@ == seq![41u8]
            && kept.directory_removal == Some(47u8),
        _ => false,
    });
}

pub fn check_effect_refusals_and_resume(prior: Option<WorkspaceEffect<u8, u8, u8, u8>>, lease: ActiveOpLease) {
    let decline = apply_memory_effect::<u8, u8, u8, u8>(None, LeasePlan::Decline);
    assert(decline == Ok(None));
    let conflict = apply_memory_effect::<u8, u8, u8, u8>(None, LeasePlan::Conflict);
    assert(conflict is Err);
    let absent = apply_memory_effect::<u8, u8, u8, u8>(None, LeasePlan::Restart(lease));
    assert(absent is Err);
    let ghost old = prior;
    let resumed = apply_memory_effect(prior, LeasePlan::Resume);
    assert(resumed == Ok(old));
}

pub fn check_effect_first_replacement(lease: ActiveOpLease) {
    let ghost supplied = lease;
    let result = apply_memory_effect::<u8, u8, u8, u8>(None, LeasePlan::Replace(lease));
    assert(match result { Ok(Some(next)) => next.lease == supplied
        && next.originating_fence == lease_facts(&supplied).2
        && next.target is None && next.discarded_initialization is None
        && next.agents@.len() == 0 && next.worktrees@.len() == 0
        && next.directory_removal is None, _ => false });
}

pub fn check_removal_decode(decode: impl FnOnce(u8) -> Result<u8, u8>) {
    let result = decode_removal_incumbent(Some(7), Some(false), decode);
    assert(result == Ok::<Option<u8>, u8>(None)); // checks removal_decode_result with check_removal_decode in writer::removal_decode_checks_binding_before_running_the_decoder
}

pub fn check_discovery_row(rows: &mut Vec<u8>, scope: &WorkScope<'_>,
    candidate: u8, revision: u64, shard: u16, canonical: u16)
    requires buckets_sorted(scope.buckets@),
{
    let ghost before = rows@;
    let result = append_discovery_row(rows, candidate, scope, revision, shard, canonical);
    assert((result is Ok) == (revision == scope.placement_revision && shard == canonical && scope.buckets@.contains(shard))); // checks discovery_row_result with check_discovery_row in writer::discovery_rejects_an_outside_row_and_uses_the_last_key
    assert(result is Ok ==> rows@ == before.push(candidate));
    assert(result is Err ==> rows@ == before);
}

pub fn check_discovery_cursor(rows: &[u8], limit: u16, revision: u64) {
    let result = discovery_cursor(rows, limit, revision);
    assert((result is Some) == (rows@.len() > 0 && rows@.len() == limit as int));
    assert(result is Some ==> *result->Some_0.after == rows@[rows@.len() - 1] && result->Some_0.placement_revision == revision); // checks cursor_result with check_discovery_cursor in writer::discovery_rejects_an_outside_row_and_uses_the_last_key
    let values = [17u8, 41u8];
    let full = discovery_cursor(&values, 2, 3);
    assert(full is Some && *full->Some_0.after == 41 && full->Some_0.placement_revision == 3);
    let short = discovery_cursor(&values, 3, 3);
    assert(short is None);
}

pub fn check_scope_permit(scope: &WorkScope<'_>, protocol: u32, placement: ClaimPlacement<'_>,
    schedule: WorkSchedule<'_>, now: &str)
    requires buckets_sorted(scope.buckets@),
{
    let ghost coordinates = placement;
    let ghost work = schedule;
    let placed = scope.accepts_placement(placement.revision, placement.shard, placement.canonical_shard);
    let result = scope_permit(scope, protocol, placement, schedule, now);
    assert(result is Some ==> scope.protocol == protocol && coordinates.candidate_parent@ == coordinates.workspace_parent@); // checks scope_permit_result with check_scope_permit in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
    let ghost runnable = work.status is Preparing || work.status is Removing;
    let ghost ready = !lexically_before(encode_utf8(now@), encode_utf8(work.ready_at@));
    let ghost unheld = match work.lease_until {
        Some(expiry) => !lexically_before(encode_utf8(now@), encode_utf8(expiry@)),
        None => true,
    };
    assert((result is Some) == (scope.protocol == protocol
        && coordinates.candidate_parent@ == coordinates.workspace_parent@
        && placed && runnable && ready && unheld));
    assert(placed == (scope.placement_revision == coordinates.revision
        && coordinates.shard == coordinates.canonical_shard && scope.buckets@.contains(coordinates.shard)));
}

pub fn check_parent_permit(scope: ScopePermit, parent: ParentSnapshot<'_>, revision: u64) {
    let ghost observed = parent;
    let result = parent_permit(scope, parent, revision);
    assert((result is Some) == (observed.parent_owner@ == observed.workspace_owner@ && !observed.create_owns_workspace && !observed.archive_pending // checks parent_permit_result with check_parent_permit in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
        && !observed.capturing && !(observed.status is Rotating) && !(observed.status is Reviving)
        && (!observed.deferred || observed.bootstrap_ready)));
    if let Some(permit) = result {
        let selected = permit.revision();
        assert(selected == revision);
    }
}

pub fn check_parent_revision(parent: &ParentPermit) {
    let result = parent.revision();
    assert(result == permitted_parent_revision(parent)); // checks parent_revision_result with check_parent_revision in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
}

pub fn check_parent_locked(parent: ParentPermit, rows: u64) {
    let result = parent_locked(parent, rows);
    assert((result is Some) == (rows == 1)); // checks locked_result with check_parent_locked in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
}

pub fn check_floor(parent: LockedParent, write: Result<(), u8>) {
    let ghost observed = write;
    let result = floor_retained(parent, write);
    assert(match observed { Ok(()) => result is Ok, Err(error) => result == Err(error) }); // checks floor_result with check_floor in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
}

pub fn check_stage_work(floor: FloorRetained, row: Option<u8>) {
    let ghost ordinary = row;
    let result = stage_work(floor, row);
    assert(match ordinary { // checks stage_work_result with check_stage_work in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
        Some(value) => result is Some && ordinary_workspace(&result->Some_0) == value,
        None => result is None,
    });
}

pub fn check_stage_numbered(work: StagedWork<u8>, applied: bool) {
    let ghost ordinary = ordinary_workspace(&work);
    let result = stage_numbered(work, applied);
    assert((result is Some) == applied); // checks stage_numbered_result with check_stage_numbered in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
    assert(result is Some ==> staged_workspace(&result->Some_0) == ordinary);
}

pub fn check_finish_claim(claim: StagedClaim<u8>, commit: Commit<u8>) {
    let ghost workspace = staged_workspace(&claim);
    let ghost observed = commit;
    let result = finish_claim(claim, commit);
    assert(match observed { // checks finish_claim_result with check_finish_claim in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
        Commit::Committed => result == Ok(Some(workspace)),
        Commit::Retry => result == Ok(None),
        Commit::Unknown(error) | Commit::Failed(error) => result == Err(error),
    });
}

pub fn check_orphan(evidence: u8, aborted: Result<(), u8>, active: bool) {
    let result = orphan_after_abort(evidence, aborted, active);
    assert((result is None) == active && (!active ==> result == Some(evidence))); // checks orphan_result with check_orphan in writer::scoped_transaction_requires_each_write_and_a_confirmed_commit
    let retained = orphan_after_abort(17u8, Err(9u8), false);
    assert(retained == Some(17u8));
    let refused = orphan_after_abort(17u8, Ok::<(), u8>(()), true);
    assert(refused is None);
}

pub fn check_memory_kind(matches_expected: bool, parent: ParentSnapshot<'_>, schedule: WorkSchedule<'_>, now: &str) {
    let ghost owner = parent;
    let ghost work = schedule;
    let result = memory_claim_kind(matches_expected, parent, schedule, now);
    let ghost parent_allows = owner.parent_owner@ == owner.workspace_owner@ && !owner.create_owns_workspace && !owner.archive_pending
        && !owner.capturing && !(owner.status is Rotating) && !(owner.status is Reviving)
        && (!owner.deferred || owner.bootstrap_ready);
    let ghost time_allows = !lexically_before(encode_utf8(now@), encode_utf8(work.ready_at@))
        && match work.lease_until {
            Some(expiry) => !lexically_before(encode_utf8(now@), encode_utf8(expiry@)),
            None => true,
        };
    assert(match result { // checks memory_claim_kind_result with check_memory_kind in writer::memory_claim_refuses_before_advancing_a_revision
        Some(kind) => matches_expected && parent_allows && time_allows
            && (kind is CreateWorkspace && work.status is Preparing || kind is RemoveWorkspace && work.status is Removing),
        None => !(matches_expected && parent_allows && time_allows && (work.status is Preparing || work.status is Removing)),
    });
}

pub fn check_memory_write(effect: WorkspaceEffect<u8, u8, u8, u8>, request: MemoryWriteRequest<'_>) {
    let ghost selected = effect;
    let ghost ordinary = request;
    let result = plan_memory_write(effect, request);
    let ghost requested = encode_utf8(ordinary.requested_expiry@);
    let ghost numbered = encode_utf8(ordinary.numbered_expiry@);
    let ghost expiry = if lexically_before(numbered, requested) {
        ordinary.numbered_expiry@
    } else {
        ordinary.requested_expiry@
    };
    let ghost nonblank = exists |i: int| 0 <= i < ordinary.holder@.len() && !(#[trigger] ordinary.holder@[i]).is_whitespace();
    let ghost valid = nonblank && lexically_before(encode_utf8(ordinary.now@), encode_utf8(expiry));
    assert((result == Err::<MemoryWrite<WorkspaceEffect<u8, u8, u8, u8>>, _>(MemoryWriteError::InvalidLease)) == !valid); // checks memory_write_result with check_memory_write in writer::memory_writes_keep_the_effect_and_give_work_errors_priority
    assert((result == Err::<MemoryWrite<WorkspaceEffect<u8, u8, u8, u8>>, _>(MemoryWriteError::FenceExhausted)) == (valid && ordinary.work_fence == u64::MAX));
    assert((result == Err::<MemoryWrite<WorkspaceEffect<u8, u8, u8, u8>>, _>(MemoryWriteError::RevisionExhausted))
        == (valid && ordinary.work_fence < u64::MAX && ordinary.previous_revision == u64::MAX));
    assert(match result {
        Ok(plan) => plan.effect == selected && plan.holder == ordinary.holder && plan.expiry@ == expiry
            && plan.fence == ordinary.work_fence && plan.next_fence as int == ordinary.work_fence as int + 1
            && plan.revision as int == ordinary.previous_revision as int + 1,
        Err(_) => true,
    });
}

pub fn check_renewal(previous: OrdinaryCustody<'_>, actual: OrdinaryCustody<'_>) {
    let ghost before = previous;
    let ghost after = actual;
    let result = ordinary_renews(previous, actual);
    assert(result == (before.holder@ == after.holder@ && before.fence == after.fence // checks renewal_result with check_renewal in writer::publication_rejects_shortened_expiry_and_keeps_lookup_error_order
        && !lexically_before(encode_utf8(after.expiry@), encode_utf8(before.expiry@))));
}

pub fn check_publication_records(effect: Option<u8>, workspace: Option<u32>) {
    let missing = publication_records(None::<u8>, None::<u32>);
    assert(missing == Err::<(u8, u32), _>(PublicationLookupError::MissingEffect)); // checks publication_records_result with check_publication_records in writer::publication_rejects_shortened_expiry_and_keeps_lookup_error_order
    let present = publication_records(Some(7u8), Some(3u32));
    assert(present == Ok((7u8, 3u32)));
    let result = publication_records(effect, workspace);
    assert(match (effect, workspace) {
        (None, _) => result == Err(PublicationLookupError::MissingEffect),
        (Some(_), None) => result == Err(PublicationLookupError::MissingWorkspace),
        (Some(e), Some(w)) => result == Ok((e, w)),
    });
}


pub fn check_memory_creation(preparation: MemoryPreparation, request: ClaimRequest, id: String)
    requires preparation.work_lease_present,
{
    let result = plan_memory_creation(preparation, None, id, request);
    assert(result is Decline); // checks memory_creation_result with check_memory_creation in writer::memory_creation_requires_unclaimed_preparation
}

pub fn check_scoped_commit_examples() {
    let buckets = [5u16];
    let scope = WorkScope { member_instance_id: "worker", protocol: 7, buckets: &buckets, placement_revision: 3 };
    let denied = scope_permit(
        &scope, 8,
        ClaimPlacement { revision: 3, shard: 5, canonical_shard: 5, candidate_parent: "parent", workspace_parent: "parent" },
        WorkSchedule { status: WorkspaceStatus::Preparing, ready_at: "now", lease_until: None },
        "now",
    );
    assert(denied is None);
    let admitted = scope_permit(
        &scope, 7,
        ClaimPlacement { revision: 3, shard: 5, canonical_shard: 5, candidate_parent: "parent", workspace_parent: "parent" },
        WorkSchedule { status: WorkspaceStatus::Preparing, ready_at: "now", lease_until: None },
        "now",
    );
    assert(admitted is Some);
    let Some(scope) = admitted else { return; };
    let selected = parent_permit(scope, ParentSnapshot {
        parent_owner: "owner", workspace_owner: "owner", create_owns_workspace: false, archive_pending: false,
        capturing: false, deferred: false, bootstrap_ready: false, status: SandboxStatus::Active,
    }, 33);
    assert(selected is Some);
    let Some(parent) = selected else { return; };
    let revision = parent.revision();
    assert(revision == 33);
    let locked = parent_locked(parent, 1);
    assert(locked is Some);
    let Some(locked) = locked else { return; };
    let retained = floor_retained(locked, Ok::<(), u8>(()));
    assert(retained is Ok);
    let Ok(floor) = retained else { return; };
    let work = stage_work(floor, Some(41u8));
    assert(work is Some);
    let Some(work) = work else { return; };
    let claim = stage_numbered(work, true);
    assert(claim is Some);
    let Some(claim) = claim else { return; };
    let granted = finish_claim(claim, Commit::<u8>::Committed);
    assert(granted == Ok(Some(41u8)));
}

pub fn check_concrete_discovery() {
    let buckets = [5u16];
    let scope = WorkScope { member_instance_id: "worker", protocol: 7, buckets: &buckets, placement_revision: 3 };
    let mut rows = Vec::<u8>::new();
    let refused = append_discovery_row(&mut rows, 17u8, &scope, 3, 4, 4);
    assert(refused is Err && rows@.len() == 0);
    let accepted = append_discovery_row(&mut rows, 41u8, &scope, 3, 5, 5);
    assert(accepted is Ok && rows@ == seq![41u8]);
}

pub fn check_concrete_removal_decode() {
    let success = decode_removal_incumbent(
        Some(17u8), Some(true),
        |raw: u8| -> (answer: Result<u8, u8>) ensures answer == Ok(raw) { Ok(raw) },
    );
    assert(success == Ok(Some(17u8)));
    let corrupt = decode_removal_incumbent(
        Some(31u8), None,
        |raw: u8| -> (answer: Result<u8, u8>) ensures answer == Err(raw) { Err(raw) },
    );
    assert(corrupt == Err(31u8));
}

}

include!("workspace_client.rs");
include!("workspace_attempt_client.rs");

include!("removal_client.rs");
include!("fenced_timeout_client.rs");
include!("operation_context_client.rs");
include!("fenced_driver_client.rs");
#[path = "driver_rules_client.rs"]
mod driver_rules_client;

#[path = "workspace_parent_client.rs"]
mod workspace_parent_client;
#[path = "workspace_displacement_client.rs"]
mod workspace_displacement_client;
mod workspace_native_pin_client;

include!("agent_create_end_client.rs");

include!("ownership_client.rs");

include!("receiver_maintenance_client.rs");

#[path = "receiver_renewal_client.rs"]
mod receiver_renewal;

#[path = "sandbox_dispatch_client.rs"]
mod sandbox_dispatch_client;

#[path = "create_workspace_client.rs"]
mod create_workspace_client;
#[path = "create_workspace_prepared_client.rs"]
mod create_workspace_prepared_client;
#[path = "create_workspace_runtime_client.rs"]
mod create_workspace_runtime_client;
#[path = "create_workspace_publication_client.rs"]
mod create_workspace_publication_client;
#[path = "create_workspace_guarded_publication_client.rs"]
mod create_workspace_guarded_publication_client;
#[path = "create_workspace_setup_client.rs"]
mod create_workspace_setup_client;
#[path = "create_workspace_readiness_client.rs"]
mod create_workspace_readiness_client;

#[path = "prepared_store_postimage_client.rs"]
mod prepared_store_postimage_client;

#[path = "image_provider_client.rs"]
mod image_provider_client;

#[path = "create_workspace_claim_transaction_client.rs"]
mod create_workspace_claim_transaction_client;
#[path = "create_workspace_provenance_client.rs"]
mod create_workspace_provenance_client;
#[path = "create_workspace_parent_read_client.rs"]
mod create_workspace_parent_read_client;
#[path = "create_workspace_memory_custody_client.rs"]
mod create_workspace_memory_custody_client;
#[path = "receiver_authority_client.rs"]
mod receiver_authority_client;
mod receiver_composition_client;
mod sandbox_terminal_client;
#[path = "provision_runtime_binding_client.rs"]
mod provision_runtime_binding_client;

#[path = "cold_home_marker_client.rs"]
mod cold_home_marker_client;

#[path = "cold_progress_commit_client.rs"]
mod cold_progress_commit_client;

#[path = "create_home_save_client.rs"]
mod create_home_save_client;

#[path = "create_publication_completion_client.rs"]
mod create_publication_completion_client;

#[path = "create_publication_parent_client.rs"]
mod create_publication_parent_client;

#[path = "create_publication_precommit_client.rs"]
mod create_publication_precommit_client;

#[path = "create_rollback_companion_client.rs"]
mod create_rollback_companion_client;

#[path = "create_rollback_completion_client.rs"]
mod create_rollback_completion_client;

#[path = "prepared_child_publication_client.rs"]
mod prepared_child_publication_client;

#[path = "agent_cleanup_retry_client.rs"]
mod agent_cleanup_retry_client;

#[path = "delete_settlement_client.rs"]
mod delete_settlement_client;

#[path = "provision_publication_preparation_client.rs"]
mod provision_publication_preparation_client;

#[path = "workspace_removal_terminal_client.rs"]
mod workspace_removal_terminal_client;
#[path = "create_workspace_terminal_frame_client.rs"]
mod create_workspace_terminal_frame_client;
#[path = "create_workspace_write_frame_client.rs"]
mod create_workspace_write_frame_client;
#[path = "workspace_memory_renewal_client.rs"]
mod workspace_memory_renewal_client;

mod provision_coverage_quote_client;
mod provision_missing_funding_client;

mod provision_live_funding_client;
mod provision_pending_recovery_client;

#[path = "provision_cold_entry_client.rs"]
mod provision_cold_entry_client;

#[path = "provision_pre_post_client.rs"]
mod provision_pre_post_client;

mod provision_provider_handover_client;

#[path = "create_workspace_memory_target_client.rs"]
mod create_workspace_memory_target_client;
#[path = "create_workspace_process_client.rs"]
mod create_workspace_process_client;
#[path = "create_workspace_prepared_admission_client.rs"]
mod create_workspace_prepared_admission_client;
#[path = "create_workspace_target_continuation_client.rs"]
mod create_workspace_target_continuation_client;
#[path = "create_workspace_claim_creation_client.rs"]
mod create_workspace_claim_creation_client;
#[path = "create_workspace_claim_entry_client.rs"]
mod create_workspace_claim_entry_client;
#[path = "create_workspace_memory_terminal_client.rs"]
mod create_workspace_memory_terminal_client;
#[path = "create_workspace_memory_creation_client.rs"]
mod create_workspace_memory_creation_client;

mod restart_store_client;

#[path = "create_credential_dispatch_client.rs"]
mod create_credential_dispatch_client;

#[path = "control_helper_client.rs"]
mod control_helper_client;

#[path = "restart_predecessor_client.rs"]
mod restart_predecessor_client;

#[path = "provision_reserved_home_release_client.rs"]
mod provision_reserved_home_release_client;

#[path = "turn_publication_client.rs"]
mod turn_publication_client;

#[path = "turn_binding_authority_client.rs"]
mod turn_binding_authority_client;

#[path = "turn_input_client.rs"]
mod turn_input_client;

#[path = "restart_receiver_client.rs"]
mod restart_receiver_client;

#[path = "turn_delivery_client.rs"]
mod turn_delivery_client;
#[path = "turn_delivery_recovery_client.rs"]
mod turn_delivery_recovery_client;
#[path = "turn_delivery_publication_client.rs"]
mod turn_delivery_publication_client;

mod provision_funding_identity_client;

#[path = "provision_provider_failure_client.rs"]
mod provision_provider_failure_client;

#[path = "cold_home_marker_observation_client.rs"]
mod cold_home_marker_observation_client;

#[path = "provision_bootstrap_inputs_client.rs"]
mod provision_bootstrap_inputs_client;

mod turn_record_client;
mod turn_authority_client;
mod turn_worker_client;

mod pause_store_client;

#[path = "pause_effect_receipts_client.rs"]
mod pause_effect_receipts_client;

#[path = "receiver_claim_rules_client.rs"]
mod receiver_claim_rules;
#[path = "receiver_custody_rules_client.rs"]
mod receiver_custody_rules;

#[path = "turn_dispatch_client.rs"]
mod turn_dispatch_client;

#[path = "create_workspace_memory_lifecycle_client.rs"]
mod create_workspace_memory_lifecycle_client;

#[path = "create_workspace_memory_finish_client.rs"]
mod create_workspace_memory_finish_client;

#[path = "agent_validation_client.rs"]
mod agent_validation_client;

#[path = "agent_worktree_recovery_client.rs"]
mod agent_worktree_recovery_client;

#[path = "remove_workspace_identity_client.rs"]
mod remove_workspace_identity_client;
#[path = "remove_workspace_offline_client.rs"]
mod remove_workspace_offline_client;
#[path = "remove_workspace_ordinal_client.rs"]
mod remove_workspace_ordinal_client;


mod turn_timeout_validation_client;
mod turn_approval_validation_client;
mod turn_approval_time_client;

#[path = "remove_workspace_offline_client.rs"]
mod remove_workspace_offline_client;

#[path = "remove_workspace_ordinal_client.rs"]
mod remove_workspace_ordinal_client;

mod turn_timeout_validation_client;

mod turn_approval_validation_client;

mod turn_approval_time_client;

#[path = "remove_workspace_store_client.rs"]
mod remove_workspace_store_client;

#[path = "remove_workspace_child_work_client.rs"]
mod remove_workspace_child_work_client;

#[path = "start_agent_registry_client.rs"]
mod start_agent_registry_client;

#[path = "start_agent_staged_client.rs"]
mod start_agent_staged_client;

#[path = "start_agent_publication_client.rs"]
mod start_agent_publication_client;

#[path = "start_agent_enrollment_client.rs"]
mod start_agent_enrollment_client;

#[path = "create_workspace_memory_finish_client.rs"]
mod create_workspace_memory_finish_client;

#[path = "create_workspace_memory_lifecycle_client.rs"]
mod create_workspace_memory_lifecycle_client;

#[path = "start_agent_memory_client.rs"]
mod start_agent_memory_client;

#[path = "start_agent_memory_hierarchy_client.rs"]
mod start_agent_memory_hierarchy_client;

#[path = "start_agent_memory_order_client.rs"]
mod start_agent_memory_order_client;

#[path = "start_agent_memory_records_client.rs"]
mod start_agent_memory_records_client;
#[path = "start_agent_registry_client.rs"]
mod start_agent_registry_client;

#[path = "start_agent_staged_client.rs"]
mod start_agent_staged_client;

#[path = "start_agent_publication_client.rs"]
mod start_agent_publication_client;
#[path = "start_agent_enrollment_client.rs"]
mod start_agent_enrollment_client;
