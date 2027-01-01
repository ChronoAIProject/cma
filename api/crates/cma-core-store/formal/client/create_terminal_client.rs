use cma_core_store::create_rollback::create_terminal_rules::{
    child_end, child_is_ended, child_lease_is_shared, create_failure, end_is_committed, end_is_notified, fails_reserved_workspace,
    no_home_mark, one_comparison, one_judgement, one_late, parent_check, parent_is_unchanged, rolled_back_create_is_own, slot_release_is_own,
    startup_children_are_own, terminal_step, ChildEnd, ObservedParent, ParentCheck, RolledBackCreate, SlotRelease, StartupChildren, TerminalStep,
};
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationResource, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;

verus! {
    pub fn a_rollback_ends_its_own_create(sandbox: &str, other: &str) requires other@ != sandbox@ {
        let cold = RolledBackCreate { kind: MajorOpKind::ProvisionSandbox, sandbox_id: sandbox, parent_id: sandbox, parent_status: SandboxStatus::Provisioning, has_startup: false };
        let own = rolled_back_create_is_own(cold);
        let prepared = rolled_back_create_is_own(RolledBackCreate { kind: MajorOpKind::ClaimPreparedSandbox, has_startup: true, ..cold });
        let foreign = rolled_back_create_is_own(RolledBackCreate { parent_id: other, ..cold });
        let ended = rolled_back_create_is_own(RolledBackCreate { parent_status: SandboxStatus::Failed, ..cold });
        let started = rolled_back_create_is_own(RolledBackCreate { has_startup: true, ..cold });
        let bare = rolled_back_create_is_own(RolledBackCreate { kind: MajorOpKind::ClaimPreparedSandbox, ..cold });
        assert(own && prepared && !foreign && !ended && !started && !bare); // checks rolled_back_create_rule with create_terminal_client::a_rollback_ends_its_own_create in create_terminal::a_rollback_ends_its_own_create
    }

    pub fn each_cause_has_its_own_failure() {
        let late = create_failure(RollbackCause::Deadline);
        let refused = create_failure(RollbackCause::EffectRefused);
        let expired = create_failure(RollbackCause::CreateCredentialExpiry);
        assert(late.0@ == "sandbox_create_timeout"@ && refused.0@ == "sandbox_create_refused"@ && expired.0@ == "terminal_security"@ && late.1@ == refused.1@ && late.1@ == "Sandbox creation did not complete"@ && expired.1@ == "The managed Sandbox credential expires within the safety margin"@); // checks create_failure_rule with create_terminal_client::each_cause_has_its_own_failure in create_terminal::each_cause_has_its_own_failure
    }

    pub fn only_a_provisioning_parent_is_locked() {
        let open = parent_check(SandboxStatus::Provisioning);
        let failed = parent_check(SandboxStatus::Failed);
        let active = parent_check(SandboxStatus::Active);
        assert(open is CompareAndLock && failed is ReadReceipt && active is ReadReceipt); // checks parent_check_rule with create_terminal_client::only_a_provisioning_parent_is_locked in create_terminal::only_a_provisioning_parent_is_locked
    }

    pub fn a_changed_parent_is_refused<O, R, H, FO: Copy + FnOnce(&O, &O) -> bool, FR: Copy + FnOnce(&R, &R) -> bool, FH: Copy + FnOnce(&H, &H) -> bool>(
        owner: &str, other: &str, origin: &O, moved: &O, runtime: &R, started: &R, home: &H, bound: &H, same_origin: FO, same_runtime: FR, same_home: FH,
    )
        requires
            other@ != owner@,
            same_origin.requires((origin, origin)), one_comparison(same_origin, origin, origin), same_origin.ensures((origin, origin), true),
            same_origin.requires((moved, origin)), one_comparison(same_origin, moved, origin), same_origin.ensures((moved, origin), false),
            same_runtime.requires((runtime, runtime)), one_comparison(same_runtime, runtime, runtime), same_runtime.ensures((runtime, runtime), true),
            same_runtime.requires((started, runtime)), one_comparison(same_runtime, started, runtime), same_runtime.ensures((started, runtime), false),
            same_home.requires((home, home)), one_comparison(same_home, home, home), same_home.ensures((home, home), true),
            same_home.requires((bound, home)), one_comparison(same_home, bound, home), same_home.ensures((bound, home), false),
    {
        let unread_origin = |stored: &O, observed: &O| -> (same: bool) requires false, { true };
        let unread_runtime = |stored: &R, observed: &R| -> (same: bool) requires false, { true };
        let unread_home = |stored: &H, observed: &H| -> (same: bool) requires false, { true };
        let seen = ObservedParent { owner, origin, revision: 7, runtime, home };
        let same = parent_is_unchanged(&ObservedParent { owner, origin, revision: 7, runtime, home }, &seen, same_origin, same_runtime, same_home);
        let sold = parent_is_unchanged(&ObservedParent { owner: other, origin, revision: 7, runtime, home }, &seen, unread_origin, unread_runtime, unread_home);
        let sprung = parent_is_unchanged(&ObservedParent { owner, origin: moved, revision: 7, runtime, home }, &seen, same_origin, unread_runtime, unread_home);
        let newer = parent_is_unchanged(&ObservedParent { owner, origin, revision: 8, runtime, home }, &seen, same_origin, unread_runtime, unread_home);
        let live = parent_is_unchanged(&ObservedParent { owner, origin, revision: 7, runtime: started, home }, &seen, same_origin, same_runtime, unread_home);
        let housed = parent_is_unchanged(&ObservedParent { owner, origin, revision: 7, runtime, home: bound }, &seen, same_origin, same_runtime, same_home);
        assert(same && !sold && !sprung && !newer && !live && !housed); // checks parent_unchanged_rule with create_terminal_client::a_changed_parent_is_refused in create_terminal::a_changed_parent_is_refused
    }

    pub fn only_a_written_end_reaches_the_children() {
        let written = terminal_step(Confirmed::Applied(()));
        let replayed = terminal_step(Confirmed::Replayed(()));
        let stale = terminal_step(Confirmed::StaleFence);
        let superseded = terminal_step(Confirmed::Superseded);
        assert(written is EndChildren && replayed is ConfirmReplay && stale is Return && superseded is Return); // checks terminal_step_rule with create_terminal_client::only_a_written_end_reaches_the_children in create_terminal::only_a_written_end_reaches_the_children
    }

    pub fn only_a_stored_end_is_notified() {
        let written = end_is_notified(Confirmed::Applied(()));
        let replayed = end_is_notified(Confirmed::Replayed(()));
        let stale = end_is_notified(Confirmed::StaleFence);
        let superseded = end_is_notified(Confirmed::Superseded);
        assert(written && replayed && !stale && !superseded); // checks end_notified_rule with create_terminal_client::only_a_stored_end_is_notified in create_terminal::only_a_stored_end_is_notified
    }

    pub fn a_startup_fails_only_its_own_children<A, E, FA: Copy + FnOnce() -> Result<A, E>, FE: FnOnce() -> Result<A, E>, FS: Copy + FnOnce(&A) -> bool, FD: FnOnce(&A) -> bool>(
        sandbox: &str, owner: &str, agent: &str, workspace: &str, other: &str, stored: FA, unreadable: FE, same: FS, changed: FD, Ghost(row): Ghost<A>, Ghost(error): Ghost<E>,
    )
        requires
            other@ != sandbox@, other@ != owner@, other@ != agent@, other@ != workspace@,
            stored.requires(()), one_late(stored), stored.ensures((), Ok(row)),
            unreadable.requires(()), one_late(unreadable), unreadable.ensures((), Err(error)),
            same.requires((&row,)), one_judgement(same, &row), same.ensures((&row,), true),
            changed.requires((&row,)), one_judgement(changed, &row), changed.ensures((&row,), false),
    {
        let unread = || -> (agent: Result<A, E>) requires false, { stored() };
        let unjudged = |agent: &A| -> (same: bool) requires false, { true };
        let children = StartupChildren {
            sandbox_id: sandbox, owner, agent_id: agent, workspace_id: workspace, workspace_sandbox: sandbox, workspace_owner: owner,
            worktree_sandbox: sandbox, worktree_workspace: workspace, worktree_owner: owner, worktree_agent: Some(agent),
        };
        let own = startup_children_are_own(children, stored, same);
        let edited = startup_children_are_own(children, stored, changed);
        let corrupt = startup_children_are_own(children, unreadable, unjudged);
        let moved = startup_children_are_own(StartupChildren { workspace_sandbox: other, ..children }, unread, unjudged);
        let sold = startup_children_are_own(StartupChildren { workspace_owner: other, ..children }, unread, unjudged);
        let strayed = startup_children_are_own(StartupChildren { worktree_sandbox: other, ..children }, unread, unjudged);
        let detached = startup_children_are_own(StartupChildren { worktree_workspace: other, ..children }, unread, unjudged);
        let taken = startup_children_are_own(StartupChildren { worktree_owner: other, ..children }, unread, unjudged);
        let foreign = startup_children_are_own(StartupChildren { worktree_agent: Some(other), ..children }, unread, unjudged);
        let idle = startup_children_are_own(StartupChildren { worktree_agent: None, ..children }, unread, unjudged);
        assert(own == Ok::<bool, E>(true) && edited == Ok::<bool, E>(false) && corrupt == Err::<bool, E>(error) && moved == Ok::<bool, E>(false) && sold == Ok::<bool, E>(false) && strayed == Ok::<bool, E>(false) && detached == Ok::<bool, E>(false) && taken == Ok::<bool, E>(false) && foreign == Ok::<bool, E>(false) && idle == Ok::<bool, E>(false)); // checks startup_children_rule with create_terminal_client::a_startup_fails_only_its_own_children in create_terminal::a_startup_fails_only_its_own_children
    }

    pub fn an_ended_create_without_a_home_says_so<H>(home: &H) {
        let bare = no_home_mark::<H>(None);
        let housed = no_home_mark(Some(home));
        assert(bare == Some(true) && housed is None); // checks no_home_mark_rule with create_terminal_client::an_ended_create_without_a_home_says_so in create_terminal::an_ended_create_without_a_home_says_so
    }

    pub fn only_a_create_rollback_releases_the_slot(operation: &str, empty: &str, sandbox: &OperationResource, agent: &OperationResource)
        requires operation@.len() > 0, empty@.len() == 0, sandbox is Sandbox, agent is Agent,
    {
        let cold = SlotRelease { resource: sandbox, phase: OpExecPhase::FencingRollback, kind: MajorOpKind::ProvisionSandbox, operation_id: operation, origin_fence: 2, fence: 2 };
        let own = slot_release_is_own(cold);
        let taken = slot_release_is_own(SlotRelease { kind: MajorOpKind::ClaimPreparedSandbox, fence: 5, ..cold });
        let child = slot_release_is_own(SlotRelease { resource: agent, ..cold });
        let running = slot_release_is_own(SlotRelease { phase: OpExecPhase::Executing, ..cold });
        let pause = slot_release_is_own(SlotRelease { kind: MajorOpKind::PauseSandbox, ..cold });
        let nameless = slot_release_is_own(SlotRelease { operation_id: empty, ..cold });
        let unborn = slot_release_is_own(SlotRelease { origin_fence: 0, ..cold });
        let later = slot_release_is_own(SlotRelease { origin_fence: 3, ..cold });
        assert(own && taken && !child && !running && !pause && !nameless && !unborn && !later); // checks slot_release_rule with create_terminal_client::only_a_create_rollback_releases_the_slot in create_terminal::only_a_create_rollback_releases_the_slot
    }

    pub fn only_a_written_end_is_committed() {
        let written = end_is_committed(Some(Confirmed::Applied(())));
        let replayed = end_is_committed(Some(Confirmed::Replayed(())));
        let stale = end_is_committed(Some(Confirmed::StaleFence));
        let superseded = end_is_committed(Some(Confirmed::Superseded));
        let failed = end_is_committed(None);
        assert(written && !replayed && !stale && !superseded && !failed); // checks end_committed_rule with create_terminal_client::only_a_written_end_is_committed in create_terminal::only_a_written_end_is_committed
    }

    pub fn only_a_cold_create_fails_its_reserved_workspace() {
        let cold = fails_reserved_workspace(MajorOpKind::ProvisionSandbox);
        let prepared = fails_reserved_workspace(MajorOpKind::ClaimPreparedSandbox);
        assert(cold && !prepared); // checks reserved_workspace_rule with create_terminal_client::only_a_cold_create_fails_its_reserved_workspace in create_terminal::only_a_cold_create_fails_its_reserved_workspace
    }

    pub fn a_startup_comes_before_a_reserved_workspace(startup: u64, workspace: u32) {
        let prepared = child_end::<u64, u32>(Some(startup), None);
        let both = child_end(Some(startup), Some(workspace));
        let cold = child_end::<u64, u32>(None, Some(workspace));
        let bare = child_end::<u64, u32>(None, None);
        assert(prepared == ChildEnd::<u64, u32>::Startup(startup) && both == ChildEnd::<u64, u32>::Startup(startup) && cold == ChildEnd::<u64, u32>::Workspace(workspace) && bare is None); // checks child_end_rule with create_terminal_client::a_startup_comes_before_a_reserved_workspace in create_terminal::a_startup_comes_before_a_reserved_workspace
    }

    pub fn both_children_hold_one_lease<L, F: Copy + FnOnce(&L, &L) -> bool>(held: &L, copied: &L, other: &L, same: F)
        requires
            same.requires((copied, held)), one_comparison(same, copied, held), same.ensures((copied, held), true),
            same.requires((other, held)), one_comparison(same, other, held), same.ensures((other, held), false),
    {
        let unread = |worktree: &L, workspace: &L| -> (same: bool) requires false, { true };
        let shared = child_lease_is_shared(held, Some(copied), same);
        let foreign = child_lease_is_shared(held, Some(other), same);
        let missing = child_lease_is_shared(held, None, unread);
        assert(shared && !foreign && !missing); // checks shared_lease_rule with create_terminal_client::both_children_hold_one_lease in create_terminal::both_children_hold_one_lease
    }

    pub fn only_an_applied_write_ends_a_child() {
        let applied = child_is_ended(TransitionOutcome::Applied);
        let stale = child_is_ended(TransitionOutcome::StaleFence);
        let superseded = child_is_ended(TransitionOutcome::Superseded);
        assert(applied && !stale && !superseded); // checks child_ended_rule with create_terminal_client::only_an_applied_write_ends_a_child in create_terminal::only_an_applied_write_ends_a_child
    }

    #[allow(unused_imports)]
    use cma_core_store::create_rollback::create_terminal_rules::*;

    /// The same inputs have one answer.
    proof fn parent_is_unchanged_has_one_answer<O, R, H, Call2: FnOnce(&O, &O) -> bool, Call3: FnOnce(&R, &R) -> bool, Call4: FnOnce(&H, &H) -> bool>(
        stored: &ObservedParent<'_, O, R, H>, observed: &ObservedParent<'_, O, R, H>, same_origin: Call2, same_runtime: Call3, same_home: Call4, one: bool, other: bool,
    )
        requires
            reads_origin(stored, observed) ==> same_origin.requires((stored.origin, observed.origin))
                && one_comparison(same_origin, stored.origin, observed.origin),
            reads_runtime(stored, observed, same_origin) ==> same_runtime.requires((stored.runtime, observed.runtime))
                && one_comparison(same_runtime, stored.runtime, observed.runtime),
            reads_home(stored, observed, same_origin, same_runtime) ==> same_home.requires((stored.home, observed.home))
                && one_comparison(same_home, stored.home, observed.home),
            parent_unchanged_rule(stored, observed, same_origin, same_runtime, same_home, one),
            parent_unchanged_rule(stored, observed, same_origin, same_runtime, same_home, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn startup_children_are_own_has_one_answer<A, E, Call1: FnOnce() -> Result<A, E>, Call2: FnOnce(&A) -> bool>(
        children: StartupChildren<'_>, stored_agent: Call1, same_agent: Call2, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            children_are_named(children) ==> stored_agent.requires(()) && one_late(stored_agent),
            forall|agent: A| children_are_named(children) && #[trigger] stored_agent.ensures((), Ok(agent))
                ==> same_agent.requires((&agent,)) && one_judgement(same_agent, &agent),
            startup_children_rule(children, stored_agent, same_agent, one),
            startup_children_rule(children, stored_agent, same_agent, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn child_lease_is_shared_has_one_answer<L, Call2: FnOnce(&L, &L) -> bool>(
        workspace: &L, worktree: Option<&L>, same: Call2, one: bool, other: bool,
    )
        requires
            worktree is Some ==> same.requires((worktree->0, workspace)) && one_comparison(same, worktree->0, workspace),
            shared_lease_rule(workspace, worktree, same, one),
            shared_lease_rule(workspace, worktree, same, other),
        ensures
            one == other,
    {
    }
}
