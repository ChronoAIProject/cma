use cma_sandbox_domain::agent::checkout::*;
use cma_sandbox_domain::agent::recovery::*;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::WorktreeStatus;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_retained_checkout(class: &str, other: &str, detail: &str, unknown: &str)
    requires
        class@ == "agent_runtime_rejected"@, other@ != class@,
        starts_with_code(detail, "agent_worktree_checkout_retained: "),
        !starts_with_code(unknown, "agent_worktree_checkout_retained: "),
{
    let retained = checkout_is_retained(class, detail);
    let foreign = checkout_is_retained(other, detail);
    let lost = checkout_is_retained(class, unknown);
    assert(retained && !foreign && !lost); // checks retained_checkout_rule with agent_recovery_client::check_retained_checkout in agent_recovery::only_two_exact_codes_leave_a_checkout_open
}

pub fn check_open_checkout(class: &str, other: &str, retained: &str, unknown: &str, neither: &str)
    requires
        class@ == "agent_runtime_rejected"@, other@ != class@,
        starts_with_code(retained, "agent_worktree_checkout_retained: "),
        starts_with_code(unknown, "runtime_mutation_outcome_unknown: "),
        !starts_with_code(neither, "agent_worktree_checkout_retained: "),
        !starts_with_code(neither, "runtime_mutation_outcome_unknown: "),
{
    let first = checkout_outcome_is_open(class, retained);
    let second = checkout_outcome_is_open(class, unknown);
    let foreign = checkout_outcome_is_open(other, unknown);
    let settled = checkout_outcome_is_open(class, neither);
    assert(first && second && !foreign && !settled); // checks open_checkout_rule with agent_recovery_client::check_open_checkout in agent_recovery::only_two_exact_codes_leave_a_checkout_open
}

pub fn check_kept_recovery(name: &str, other: &str, base: &str)
    requires name@ != other@, base.spec_bytes().len() > 0, name.spec_bytes().len() > 0,
{
    let owner = WorktreeOwner { agent: name, workspace: name, sandbox: name, owner: name };
    let now = RecoveryCounters { revision: 3, log_sequence: 5, next_fence: 4 };
    let then = RecoveryCounters { revision: 2, log_sequence: 5, next_fence: 3 };
    let failed = FailedWorktree {
        agent: Some(name), workspace: name, sandbox: name, owner: name, status: WorktreeStatus::Failed, revision: 1, base_commit: base,
    };
    let all = RecoveryEvidence {
        requester: name, admitted_at: Some(0), operation: true, name: true, branch: true, open_outcome: true, cleanup_debt: true,
    };
    let kept = recovery_is_kept(owner, now, then, failed, all);
    let foreign = recovery_is_kept(owner, now, then, FailedWorktree { owner: other, ..failed }, all);
    let later = recovery_is_kept(owner, now, now, failed, all);
    let unproved = recovery_is_kept(owner, now, then, failed, RecoveryEvidence { cleanup_debt: false, ..all });
    let undated = recovery_is_kept(owner, now, then, failed, RecoveryEvidence { admitted_at: None, ..all });
    assert(kept && !foreign && !later && !unproved && !undated); // checks kept_recovery_rule with agent_recovery_client::check_kept_recovery in agent_recovery::a_recovery_keeps_its_failed_worktree_and_evidence
}

pub fn check_recovery_chain(links: &[RecoveryLink<'_>], repeated: &[RecoveryLink<'_>], broken: &[RecoveryLink<'_>], last: &str, other: &str)
    requires
        links@.len() == 2, links@[0].kept, links@[1].kept, links@[0].operation@ != links@[1].operation@,
        links@[0].original@ != links@[0].successor@, links@[1].original@ == links@[0].successor@,
        links@[1].successor@ != links@[1].original@, links@[1].successor@ != links@[0].original@,
        last@ == links@[1].successor@, other@ != last@,
        repeated@.len() == 2, repeated@[0].operation@ == repeated@[1].operation@,
        broken@.len() == 1, !broken@[0].kept,
{
    let linked = recoveries_are_linked(links, last);
    let foreign = recoveries_are_linked(links, other);
    let again = recoveries_are_linked(repeated, last);
    let unkept = recoveries_are_linked(broken, last);
    proof {
        assert(apart(links@[0], links@[1]));
        assert(fresh_link(links@, 0) && fresh_link(links@, 1) && follows(links@, 1));
        assert(!apart(repeated@[0], repeated@[1]));
        assert(!fresh_link(repeated@, 1));
    }
    assert(linked && !foreign && !again && !unkept); // checks recovery_chain_rule with agent_recovery_client::check_recovery_chain in agent_recovery::recoveries_form_one_chain_to_the_current_worktree
}

pub fn check_recovery_startup(name: &str, other: &str)
    requires name@ != other@,
{
    let last = RecoveryStartup { operation: other, successor: name, current: name, admitted_fence: 3 };
    let own = is_recovery_startup(Some(last), 4, other);
    let early = is_recovery_startup(Some(last), 3, other);
    let moved = is_recovery_startup(Some(RecoveryStartup { current: other, ..last }), 4, other);
    let foreign = is_recovery_startup(Some(last), 4, name);
    let none = is_recovery_startup(None, 4, other);
    assert(own && !early && !moved && !foreign && !none); // checks recovery_startup_rule with agent_recovery_client::check_recovery_startup in agent_recovery::only_the_last_recovery_owns_its_startup
}

pub fn check_recovery_lease(name: &str, other: &str)
    requires name@ != other@,
{
    let last = RecoveryStartup { operation: other, successor: name, current: name, admitted_fence: 3 };
    let own = is_recovery_lease(MajorOpKind::StartAgent, Some(last), 4, other);
    let restart = is_recovery_lease(MajorOpKind::RestartAgent, Some(last), 4, other);
    let early = is_recovery_lease(MajorOpKind::StartAgent, Some(last), 3, other);
    assert(own && !restart && !early); // checks recovery_lease_rule with agent_recovery_client::check_recovery_lease in agent_recovery::only_an_agent_start_leases_the_recovery
}

} // verus!
