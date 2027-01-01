use cma_core_store::agent_lifecycle_task::rules::LifecycleBehavior;
use cma_core_store::sandbox_transactions::repository_failure::rules::{
    agent_failed_before_dispatch, allocation_is_unchanged, bootstrap_children, bootstrap_is_exclusive, bootstrap_parent_is_idle, bootstrap_workspace_is_own, confirming_purge, failure_is_published,
    first_message_is_unsent, hierarchy_is_alone, hierarchy_is_unreserved, initial_preparation_failed, is_original_allocation, is_repository_failure, names_repository, one_comparison, one_late, one_name, other_work,
    retirement_is_exclusive, review_is_confirmed, row_is_held, seal_is_new, seal_readback, start_is_running, start_is_unused, starting_agent_is_own, starting_agent_is_unsent, task_prepared_source, worktree_is_empty,
    worktree_is_removed, BootstrapParent, ChildWorktree, ConnectedSource, FailedAgent, FailedBootstrap, FailedMessage, FailedPreparation, FailedRuntime, MessagePurpose, OtherWork,
    PreparedSource, PublicSource, QueuedMessage, RepositoryTask, SealAnswer, SealReadback, StartingAgent, StoredAllocation, REPOSITORY_CLASS,
};
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn only_the_whole_prefix_names_a_repository_failure(exact: &str, longer: &str, short: &str, changed: &str)
        requires
            exact.spec_bytes() =~= REPOSITORY_CLASS@,
            longer.spec_bytes().len() > 11, longer.spec_bytes().subrange(0, 11) =~= REPOSITORY_CLASS@,
            short.spec_bytes().len() == 10,
            changed.spec_bytes().len() > 11, changed.spec_bytes()[10] != REPOSITORY_CLASS@[10],
    {
        let whole = is_repository_failure(exact);
        proof {
            assert forall|i: int| 0 <= i < 11 implies longer.spec_bytes()[i] == #[trigger] REPOSITORY_CLASS@[i] by {
                assert(longer.spec_bytes().subrange(0, 11)[i] == longer.spec_bytes()[i]);
            }
        }
        let named = is_repository_failure(longer);
        let cut = is_repository_failure(short);
        let other = is_repository_failure(changed);
        assert(whole && named && !cut && !other); // checks repository_class_rule with repository_failure_client::only_the_whole_prefix_names_a_repository_failure in repository_failure::only_a_class_with_the_whole_prefix_is_a_repository_failure
    }

    pub fn only_a_first_repository_failure_ends_the_sandbox(class: &str, unlike: &str, url: &str, commit: &str) requires names_repository(class), !names_repository(unlike),
    {
        let first = FailedPreparation { class, before: WorkspaceStatus::Preparing, is_initial: true, was_ready: false, profile_slot: Some(0), source: PreparedSource::Repository(url, None), after: WorkspaceStatus::Failed };
        let ends = initial_preparation_failed(first);
        let other = initial_preparation_failed(FailedPreparation { class: unlike, ..first });
        let ready = initial_preparation_failed(FailedPreparation { before: WorkspaceStatus::Ready, ..first });
        let later = initial_preparation_failed(FailedPreparation { is_initial: false, ..first });
        let used = initial_preparation_failed(FailedPreparation { was_ready: true, ..first });
        let second = initial_preparation_failed(FailedPreparation { profile_slot: Some(1), ..first });
        let manual = initial_preparation_failed(FailedPreparation { profile_slot: None, ..first });
        let empty = initial_preparation_failed(FailedPreparation { source: PreparedSource::Other, ..first });
        let public = initial_preparation_failed(FailedPreparation { source: PreparedSource::Public(PublicSource { url, commit }), ..first });
        let running = initial_preparation_failed(FailedPreparation { after: WorkspaceStatus::Preparing, ..first });
        assert(ends && public && !other && !ready && !later && !used && !second && !manual && !empty && !running); // checks initial_failure_rule with repository_failure_client::only_a_first_repository_failure_ends_the_sandbox in repository_failure::only_a_first_repository_failure_ends_the_sandbox
    }

    pub fn a_changed_sandbox_is_kept<R: Copy, F: Copy + FnOnce(&R, &R) -> bool, G: Copy + FnOnce() -> bool, H: FnOnce() -> bool>(owner: &str, sandbox: &str, other: &str, runtime: &R, started: &R, same_runtime: F, own: G, foreign: H) requires other@ != owner@, other@ != sandbox@,
            same_runtime.requires((runtime, runtime)), one_comparison(same_runtime, runtime, runtime), same_runtime.ensures((runtime, runtime), true),
            same_runtime.requires((started, runtime)), one_comparison(same_runtime, started, runtime), same_runtime.ensures((started, runtime), false),
            own.requires(()), one_late(own), own.ensures((), true),
            foreign.requires(()), one_late(foreign), foreign.ensures((), false),
    {
        let unread = |stored: &R, failed: &R| -> (same: bool) requires false, { true };
        let unasked = || -> (own: bool) requires false, { true };
        let failed = FailedRuntime { binding: runtime, bound_generation: Some(3), generation: 3, key_generation: 2 };
        let stored = StoredAllocation { owner, workspace_owner: owner, sandbox_id: sandbox, workspace_sandbox: sandbox, status: SandboxStatus::Active, operation: None, provision_reserved: false, runtime: Some(runtime), highest_generation: 3, key_generation: 2, workspace_profiles: 1 };
        let held = allocation_is_unchanged(stored, failed, same_runtime, own);
        let creating = allocation_is_unchanged(StoredAllocation { status: SandboxStatus::Provisioning, operation: Some((MajorOpKind::ProvisionSandbox, OpExecPhase::Executing)), ..stored }, failed, same_runtime, own);
        let claiming = allocation_is_unchanged(StoredAllocation { operation: Some((MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing)), ..stored }, failed, same_runtime, own);
        let sold = allocation_is_unchanged(StoredAllocation { workspace_owner: other, ..stored }, failed, unread, unasked);
        let moved = allocation_is_unchanged(StoredAllocation { workspace_sandbox: other, ..stored }, failed, unread, unasked);
        let paused = allocation_is_unchanged(StoredAllocation { status: SandboxStatus::Paused, ..stored }, failed, unread, unasked);
        let pausing = allocation_is_unchanged(StoredAllocation { operation: Some((MajorOpKind::PauseSandbox, OpExecPhase::Executing)), ..stored }, failed, unread, unasked);
        let fencing = allocation_is_unchanged(StoredAllocation { operation: Some((MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback)), ..stored }, failed, unread, unasked);
        let reserved = allocation_is_unchanged(StoredAllocation { provision_reserved: true, ..stored }, failed, unread, unasked);
        let stopped = allocation_is_unchanged(StoredAllocation { runtime: None, ..stored }, failed, unread, unasked);
        let newer = allocation_is_unchanged(StoredAllocation { highest_generation: 4, ..stored }, failed, unread, unasked);
        let rotated = allocation_is_unchanged(StoredAllocation { key_generation: 3, ..stored }, failed, unread, unasked);
        let shared = allocation_is_unchanged(StoredAllocation { workspace_profiles: 2, ..stored }, failed, unread, unasked);
        let unbound = allocation_is_unchanged(stored, FailedRuntime { bound_generation: None, ..failed }, unread, unasked);
        let older = allocation_is_unchanged(stored, FailedRuntime { bound_generation: Some(2), ..failed }, unread, unasked);
        let replaced = allocation_is_unchanged(StoredAllocation { runtime: Some(started), ..stored }, failed, same_runtime, unasked);
        let edited = allocation_is_unchanged(stored, failed, same_runtime, foreign);
        assert(held && creating && claiming && !sold && !moved && !paused && !pausing && !fencing && !reserved && !stopped && !newer && !rotated && !shared && !unbound && !older && !replaced && !edited); // checks allocation_unchanged_rule with repository_failure_client::a_changed_sandbox_is_kept in repository_failure::a_changed_sandbox_is_kept
    }

    pub fn an_unrecorded_sandbox_must_be_the_only_one(sandbox: &str, other: &str) requires other@ != sandbox@,
    {
        let own = is_original_allocation(Some(sandbox), sandbox, None);
        let foreign = is_original_allocation(Some(other), sandbox, Some(false));
        let only = is_original_allocation(None, sandbox, Some(false));
        let second = is_original_allocation(None, sandbox, Some(true));
        let unknown = is_original_allocation(None, sandbox, None);
        assert(own && !foreign && only && !second && !unknown); // checks original_allocation_rule with repository_failure_client::an_unrecorded_sandbox_must_be_the_only_one in repository_failure::an_unrecorded_sandbox_must_be_the_only_one
    }

    pub fn a_task_owns_the_source_it_asked_for<F: Copy + FnOnce(&str, &str) -> bool>(owner: &str, url: &str, commit: &str, repository: &str, connected: &str, moved: &str, other: &str, names_connected: F) requires other@ != owner@, other@ != url@, other@ != commit@, other@ != repository@,
            names_connected.requires((url, connected)), one_name(names_connected, url, connected), names_connected.ensures((url, connected), true),
            names_connected.requires((url, moved)), one_name(names_connected, url, moved), names_connected.ensures((url, moved), false),
    {
        let unasked = |url: &str, connected: &str| -> (same: bool) requires false, { true };
        let public = PublicSource { url, commit };
        let chosen = RepositoryTask { behavior: LifecycleBehavior::PublicRepository, owner, names_sandbox: false, names_workspace: false, repository: Some(url), reference: None, has_message: false, public: Some(public), connected: None, commit: None };
        let pinned = task_prepared_source(chosen, PreparedSource::Public(public), unasked);
        let choice = task_prepared_source(RepositoryTask { behavior: LifecycleBehavior::RepositoryChoice, ..chosen }, PreparedSource::Public(public), unasked);
        let elsewhere = task_prepared_source(chosen, PreparedSource::Public(PublicSource { url: other, commit }), unasked);
        let newer = task_prepared_source(chosen, PreparedSource::Public(PublicSource { url, commit: other }), unasked);
        let prompted = task_prepared_source(RepositoryTask { behavior: LifecycleBehavior::PromptRepository, ..chosen }, PreparedSource::Public(public), unasked);
        let shared = task_prepared_source(RepositoryTask { names_sandbox: true, ..chosen }, PreparedSource::Public(public), unasked);
        let borrowed = task_prepared_source(RepositoryTask { names_workspace: true, ..chosen }, PreparedSource::Public(public), unasked);
        let bare = task_prepared_source(RepositoryTask { repository: None, ..chosen }, PreparedSource::Public(public), unasked);
        let empty = task_prepared_source(chosen, PreparedSource::Other, unasked);
        let pin = ConnectedSource { owner, repository, connected, commit };
        let private = RepositoryTask { behavior: LifecycleBehavior::RepositoryChoice, owner, names_sandbox: false, names_workspace: false, repository: Some(repository), reference: None, has_message: true, public: None, connected: Some(pin), commit: Some(commit) };
        let source = PreparedSource::Repository(url, Some(commit));
        let own = task_prepared_source(private, source, names_connected);
        let renamed = task_prepared_source(RepositoryTask { connected: Some(ConnectedSource { connected: moved, ..pin }), ..private }, source, names_connected);
        let taken = task_prepared_source(RepositoryTask { connected: Some(ConnectedSource { owner: other, ..pin }), ..private }, source, unasked);
        let stray = task_prepared_source(RepositoryTask { repository: Some(other), ..private }, source, unasked);
        let behind = task_prepared_source(private, PreparedSource::Repository(url, Some(other)), unasked);
        let unpinned = task_prepared_source(RepositoryTask { commit: Some(other), ..private }, source, unasked);
        let silent = task_prepared_source(RepositoryTask { has_message: false, ..private }, source, unasked);
        let asked = RepositoryTask { behavior: LifecycleBehavior::ManagedRepository, owner, names_sandbox: false, names_workspace: false, repository: Some(url), reference: Some(other), has_message: true, public: None, connected: None, commit: Some(commit) };
        let resolved = task_prepared_source(asked, source, unasked);
        let branch = task_prepared_source(RepositoryTask { commit: None, ..asked }, PreparedSource::Repository(url, Some(other)), unasked);
        let head = task_prepared_source(RepositoryTask { commit: None, reference: None, ..asked }, PreparedSource::Repository(url, None), unasked);
        let unresolved = task_prepared_source(asked, PreparedSource::Repository(url, Some(other)), unasked);
        let unnamed = task_prepared_source(asked, PreparedSource::Repository(url, None), unasked);
        let replaced = task_prepared_source(asked, PreparedSource::Repository(other, Some(commit)), unasked);
        let quiet = task_prepared_source(RepositoryTask { has_message: false, ..asked }, source, unasked);
        let legacy = task_prepared_source(RepositoryTask { behavior: LifecycleBehavior::Legacy, ..asked }, source, unasked);
        assert(pinned && choice && !elsewhere && !newer && !prompted && !shared && !borrowed && !bare && !empty && own && !renamed && !taken && !stray && !behind && !unpinned && !silent && resolved && branch && head && !unresolved && !unnamed && !replaced && !quiet && !legacy); // checks task_source_rule with repository_failure_client::a_task_owns_the_source_it_asked_for in repository_failure::a_task_owns_the_source_it_asked_for
    }

    pub fn a_recorded_agent_or_a_left_worktree_keeps_the_sandbox() {
        let free = hierarchy_is_unreserved(false, Some(false));
        let recorded = hierarchy_is_unreserved(true, None);
        let left = hierarchy_is_unreserved(false, Some(true));
        let unread = hierarchy_is_unreserved(false, None);
        assert(free && !recorded && !left && !unread); // checks unreserved_rule with repository_failure_client::a_recorded_agent_or_a_left_worktree_keeps_the_sandbox in repository_failure::a_recorded_agent_or_a_left_worktree_keeps_the_sandbox
    }

    pub fn only_a_running_first_start_is_ended() {
        let starting = start_is_running(MajorOpKind::StartAgent, OpExecPhase::Executing);
        let fencing = start_is_running(MajorOpKind::StartAgent, OpExecPhase::FencingRollback);
        let other = start_is_running(MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        assert(starting && !fencing && !other); // checks running_start_rule with repository_failure_client::only_a_running_first_start_is_ended in repository_failure::only_a_running_first_start_is_ended
    }

    pub fn only_an_untouched_first_agent_is_ended(owner: &str, sandbox: &str, workspace: &str, operation: &str, agent: &str, other: &str) requires other@ != owner@, other@ != sandbox@, other@ != workspace@, other@ != operation@, other@ != agent@,
    {
        let first = StartingAgent { owner, workspace_owner: owner, sandbox_id: sandbox, workspace_sandbox: sandbox, workspace_id: workspace, failed_workspace: workspace, origin_operation: Some(operation), operation_id: operation, agent_id: agent, recorded_agent: Some(agent), status: AgentStatus::Starting, stop_requested: false, has_no_effects: true };
        let own = starting_agent_is_own(first);
        let unrecorded = starting_agent_is_own(StartingAgent { recorded_agent: None, ..first });
        let second = starting_agent_is_own(StartingAgent { recorded_agent: Some(other), ..first });
        let sold = starting_agent_is_own(StartingAgent { workspace_owner: other, ..first });
        let moved = starting_agent_is_own(StartingAgent { workspace_sandbox: other, ..first });
        let strayed = starting_agent_is_own(StartingAgent { failed_workspace: other, ..first });
        let foreign = starting_agent_is_own(StartingAgent { origin_operation: Some(other), ..first });
        let manual = starting_agent_is_own(StartingAgent { origin_operation: None, ..first });
        let ready = starting_agent_is_own(StartingAgent { status: AgentStatus::Ready, ..first });
        let stopping = starting_agent_is_own(StartingAgent { stop_requested: true, ..first });
        let used = starting_agent_is_own(StartingAgent { has_no_effects: false, ..first });
        assert(own && unrecorded && !second && !sold && !moved && !strayed && !foreign && !manual && !ready && !stopping && !used); // checks starting_agent_rule with repository_failure_client::only_an_untouched_first_agent_is_ended in repository_failure::only_an_untouched_first_agent_is_ended
    }

    pub fn only_the_asked_and_unsent_message_is_ended(task: &str, setup: &str, other: &str) requires other@ != task@,
    {
        let queued = QueuedMessage { state: FirstMessageDelivery::Queued, purpose: Some(MessagePurpose::Task), text: task, attempt: 0, dispatch_generation: 0, was_fenced: false };
        let own = first_message_is_unsent(Some(queued), Some(task), None, false);
        let edited = first_message_is_unsent(Some(queued), Some(other), Some(task), true);
        let mislabelled = first_message_is_unsent(Some(QueuedMessage { purpose: Some(MessagePurpose::Setup), ..queued }), Some(task), None, true);
        let begun = QueuedMessage { purpose: Some(MessagePurpose::Setup), text: setup, ..queued };
        let prepared = first_message_is_unsent(Some(begun), None, Some(setup), true);
        let private = first_message_is_unsent(Some(begun), None, Some(setup), false);
        let unknown = first_message_is_unsent(Some(begun), None, None, true);
        let unlike = first_message_is_unsent(Some(QueuedMessage { purpose: Some(MessagePurpose::Task), ..begun }), None, Some(setup), true);
        let unnamed = first_message_is_unsent(Some(QueuedMessage { purpose: None, ..queued }), Some(task), None, false);
        let sent = first_message_is_unsent(Some(QueuedMessage { state: FirstMessageDelivery::DispatchFenced, ..queued }), Some(task), None, false);
        let failed = first_message_is_unsent(Some(QueuedMessage { state: FirstMessageDelivery::Failed, ..queued }), Some(task), None, false);
        let tried = first_message_is_unsent(Some(QueuedMessage { attempt: 1, ..queued }), Some(task), None, false);
        let admitted = first_message_is_unsent(Some(QueuedMessage { dispatch_generation: 1, ..queued }), Some(task), None, false);
        let fenced = first_message_is_unsent(Some(QueuedMessage { was_fenced: true, ..queued }), Some(task), None, false);
        let missing = first_message_is_unsent(None, Some(task), None, false);
        assert(own && !edited && !mislabelled && prepared && !private && !unknown && !unlike && !unnamed && !sent && !failed && !tried && !admitted && !fenced && !missing); // checks unsent_message_rule with repository_failure_client::only_the_asked_and_unsent_message_is_ended in repository_failure::only_the_asked_and_unsent_message_is_ended
    }

    pub fn only_an_empty_worktree_is_ended(owner: &str, sandbox: &str, workspace: &str, agent: &str, other: &str, none: &str, commit: &str) requires none@.len() == 0, commit@.len() > 0, other@ != owner@, other@ != sandbox@, other@ != workspace@, other@ != agent@,
    {
        let child = ChildWorktree { owner, parent_owner: owner, sandbox_id: sandbox, parent_id: sandbox, workspace_id: workspace, parent_workspace: workspace, agent: Some(agent), agent_id: agent, status: WorktreeStatus::Creating, base_commit: none };
        let empty = worktree_is_empty(child);
        let sold = worktree_is_empty(ChildWorktree { parent_owner: other, ..child });
        let moved = worktree_is_empty(ChildWorktree { parent_id: other, ..child });
        let strayed = worktree_is_empty(ChildWorktree { parent_workspace: other, ..child });
        let foreign = worktree_is_empty(ChildWorktree { agent: Some(other), ..child });
        let detached = worktree_is_empty(ChildWorktree { agent: None, ..child });
        let ready = worktree_is_empty(ChildWorktree { status: WorktreeStatus::Ready, ..child });
        let filled = worktree_is_empty(ChildWorktree { base_commit: commit, ..child });
        assert(empty && !sold && !moved && !strayed && !foreign && !detached && !ready && !filled); // checks empty_worktree_rule with repository_failure_client::only_an_empty_worktree_is_ended in repository_failure::only_an_empty_worktree_is_ended
    }

    pub fn a_failed_start_has_removed_its_worktree(owner: &str, sandbox: &str, workspace: &str, agent: &str, other: &str, none: &str, commit: &str) requires other@ != owner@, other@ != sandbox@, other@ != workspace@, other@ != agent@,
    {
        let child = ChildWorktree { owner, parent_owner: owner, sandbox_id: sandbox, parent_id: sandbox, workspace_id: workspace, parent_workspace: workspace, agent: Some(agent), agent_id: agent, status: WorktreeStatus::Removed, base_commit: none };
        let removed = worktree_is_removed(child);
        let sold = worktree_is_removed(ChildWorktree { parent_owner: other, ..child });
        let moved = worktree_is_removed(ChildWorktree { parent_id: other, ..child });
        let strayed = worktree_is_removed(ChildWorktree { parent_workspace: other, ..child });
        let foreign = worktree_is_removed(ChildWorktree { agent: Some(other), ..child });
        let detached = worktree_is_removed(ChildWorktree { agent: None, ..child });
        let present = worktree_is_removed(ChildWorktree { status: WorktreeStatus::Creating, ..child });
        let filled = worktree_is_removed(ChildWorktree { base_commit: commit, ..child });
        assert(removed && !sold && !moved && !strayed && !foreign && !detached && !present && filled); // checks removed_worktree_rule with repository_failure_client::a_failed_start_has_removed_its_worktree in repository_failure::a_failed_start_has_removed_its_worktree
    }

    pub fn a_changed_row_is_not_written() {
        let held = row_is_held(1);
        let gone = row_is_held(0);
        let several = row_is_held(2);
        assert(held && !gone && !several); // checks held_row_rule with repository_failure_client::a_changed_row_is_not_written in repository_failure::a_changed_row_is_not_written
    }

    pub fn a_failed_start_names_its_own_children(owner: &str, sandbox: &str, agent: &str, other: &str) requires other@ != owner@,
    {
        let first = FailedBootstrap { owner, operation_owner: owner, names_sandbox: false, names_workspace: false, sandbox_id: Some(sandbox), agent_id: Some(agent) };
        let own = bootstrap_children(first);
        let sold = bootstrap_children(FailedBootstrap { operation_owner: other, ..first });
        let shared = bootstrap_children(FailedBootstrap { names_sandbox: true, ..first });
        let borrowed = bootstrap_children(FailedBootstrap { names_workspace: true, ..first });
        let homeless = bootstrap_children(FailedBootstrap { sandbox_id: None, ..first });
        let bare = bootstrap_children(FailedBootstrap { agent_id: None, ..first });
        assert(own == Some((sandbox, agent)) && sold is None && shared is None && borrowed is None && homeless is None && bare is None); // checks bootstrap_children_rule with repository_failure_client::a_failed_start_names_its_own_children in repository_failure::a_failed_start_names_its_own_children
    }

    pub fn only_an_agent_that_never_ran_is_ended(owner: &str, sandbox: &str, operation: &str, agent: &str, other: &str) requires other@ != owner@, other@ != sandbox@, other@ != operation@, other@ != agent@, other@ != "agent_startup_failed"@,
    {
        let failed = FailedAgent { origin_operation: Some(operation), operation_id: operation, owner, operation_owner: owner, sandbox_id: sandbox, recorded_sandbox: Some(sandbox), agent_id: agent, recorded_agent: Some(agent), status: AgentStatus::Failed, has_failure: true, was_ready: false, has_generation: false, has_conversation: false, has_turn: false, has_operation: false, has_queue: false };
        let first = FailedMessage { state: FirstMessageDelivery::Failed, attempt: 0, is_valid: true, code: Some("agent_startup_failed") };
        let own = agent_failed_before_dispatch(failed, Some(first));
        let mute = agent_failed_before_dispatch(failed, None);
        let running = agent_failed_before_dispatch(FailedAgent { has_generation: true, ..failed }, Some(first));
        let talking = agent_failed_before_dispatch(FailedAgent { has_conversation: true, ..failed }, Some(first));
        let turning = agent_failed_before_dispatch(FailedAgent { has_turn: true, ..failed }, Some(first));
        let working = agent_failed_before_dispatch(FailedAgent { has_operation: true, ..failed }, Some(first));
        let waiting = agent_failed_before_dispatch(FailedAgent { has_queue: true, ..failed }, Some(first));
        let ready = agent_failed_before_dispatch(FailedAgent { was_ready: true, ..failed }, Some(first));
        let silent = agent_failed_before_dispatch(FailedAgent { has_failure: false, ..failed }, Some(first));
        let starting = agent_failed_before_dispatch(FailedAgent { status: AgentStatus::Starting, ..failed }, Some(first));
        let sold = agent_failed_before_dispatch(FailedAgent { operation_owner: other, ..failed }, Some(first));
        let foreign = agent_failed_before_dispatch(FailedAgent { origin_operation: Some(other), ..failed }, Some(first));
        let manual = agent_failed_before_dispatch(FailedAgent { origin_operation: None, ..failed }, Some(first));
        let moved = agent_failed_before_dispatch(FailedAgent { recorded_sandbox: Some(other), ..failed }, Some(first));
        let second = agent_failed_before_dispatch(FailedAgent { recorded_agent: Some(other), ..failed }, Some(first));
        let queued = agent_failed_before_dispatch(failed, Some(FailedMessage { state: FirstMessageDelivery::Queued, ..first }));
        let held = agent_failed_before_dispatch(failed, Some(FailedMessage { state: FirstMessageDelivery::RecoveryRequired, ..first }));
        let tried = agent_failed_before_dispatch(failed, Some(FailedMessage { attempt: 1, ..first }));
        let damaged = agent_failed_before_dispatch(failed, Some(FailedMessage { is_valid: false, ..first }));
        let unlike = agent_failed_before_dispatch(failed, Some(FailedMessage { code: Some(other), ..first }));
        let unnamed = agent_failed_before_dispatch(failed, Some(FailedMessage { code: None, ..first }));
        assert(own && !mute && !running && !talking && !turning && !working && !waiting && !ready && !silent && !starting && !sold && !foreign && !manual && !moved && !second && !queued && !held && !tried && !damaged && !unlike && !unnamed); // checks failed_agent_rule with repository_failure_client::only_an_agent_that_never_ran_is_ended in repository_failure::only_an_agent_that_never_ran_is_ended
    }

    pub fn a_busy_or_shared_sandbox_is_kept(operation: &str, other: &str) requires other@ != operation@,
    {
        let first = BootstrapParent { origin_operation: Some(operation), operation_id: operation, has_operation: false, provision_reserved: false, workspace_profiles: 1 };
        let idle = bootstrap_parent_is_idle(first);
        let foreign = bootstrap_parent_is_idle(BootstrapParent { origin_operation: Some(other), ..first });
        let manual = bootstrap_parent_is_idle(BootstrapParent { origin_operation: None, ..first });
        let busy = bootstrap_parent_is_idle(BootstrapParent { has_operation: true, ..first });
        let reserved = bootstrap_parent_is_idle(BootstrapParent { provision_reserved: true, ..first });
        let shared = bootstrap_parent_is_idle(BootstrapParent { workspace_profiles: 2, ..first });
        let empty = bootstrap_parent_is_idle(BootstrapParent { workspace_profiles: 0, ..first });
        assert(idle && !foreign && !manual && !busy && !reserved && !shared && !empty); // checks idle_parent_rule with repository_failure_client::a_busy_or_shared_sandbox_is_kept in repository_failure::a_busy_or_shared_sandbox_is_kept
    }

    pub fn only_the_first_profile_workspace_is_ended<F: FnOnce() -> bool, G: FnOnce() -> bool>(owner: &str, other: &str, same: F, changed: G) requires other@ != owner@, same.requires(()), one_late(same), same.ensures((), true), changed.requires(()), one_late(changed), changed.ensures((), false),
    {
        let unasked = || -> (own: bool) requires false, { true };
        let own = bootstrap_workspace_is_own(owner, owner, Some(0), same);
        let edited = bootstrap_workspace_is_own(owner, owner, Some(0), changed);
        let sold = bootstrap_workspace_is_own(other, owner, Some(0), unasked);
        let second = bootstrap_workspace_is_own(owner, owner, Some(1), unasked);
        let manual = bootstrap_workspace_is_own(owner, owner, None, unasked);
        assert(own && !edited && !sold && !second && !manual); // checks own_workspace_rule with repository_failure_client::only_the_first_profile_workspace_is_ended in repository_failure::only_the_first_profile_workspace_is_ended
    }

    pub fn only_a_new_seal_ends_the_task(purge: &str) {
        let sealed = seal_is_new(SealAnswer::Sealed);
        let replayed = seal_is_new(SealAnswer::Replayed);
        let retired = seal_is_new(SealAnswer::Retired(purge));
        assert(sealed && !replayed && !retired); // checks new_seal_rule with repository_failure_client::only_a_new_seal_ends_the_task in repository_failure::only_a_new_seal_ends_the_task
    }

    pub fn a_refused_failure_is_not_published() {
        let applied = failure_is_published(TransitionOutcome::Applied);
        let stale = failure_is_published(TransitionOutcome::StaleFence);
        assert(applied && !stale); // checks published_failure_rule with repository_failure_client::a_refused_failure_is_not_published in repository_failure::a_refused_failure_is_not_published
    }

    pub fn a_retired_answer_names_its_purge(purge: &str) {
        let retired = confirming_purge(SealAnswer::Retired(purge));
        let sealed = confirming_purge(SealAnswer::Sealed);
        let replayed = confirming_purge(SealAnswer::Replayed);
        assert(retired == Some(purge) && sealed is None && replayed is None); // checks confirming_purge_rule with repository_failure_client::a_retired_answer_names_its_purge in repository_failure::a_retired_answer_names_its_purge
    }

    pub fn a_seal_is_read_back_with_its_receipt<R, F: Copy + FnOnce(&R, &R) -> bool>(purge: &str, other: &str, own: &R, foreign: &R, same: F) requires other@ != purge@, same.requires((own, own)), one_comparison(same, own, own), same.ensures((own, own), true),
            same.requires((foreign, own)), one_comparison(same, foreign, own), same.ensures((foreign, own), false),
    {
        let retired = seal_readback(SandboxStatus::Retired, Some(purge), SealAnswer::Sealed, (own, own), same);
        let again = seal_readback(SandboxStatus::Retired, Some(purge), SealAnswer::Retired(purge), (own, own), same);
        let moved = seal_readback(SandboxStatus::Retired, Some(purge), SealAnswer::Retired(other), (own, own), same);
        let undated = seal_readback(SandboxStatus::Retired, None, SealAnswer::Sealed, (own, own), same);
        let held = seal_readback(SandboxStatus::Retiring, None, SealAnswer::Sealed, (own, own), same);
        let replayed = seal_readback(SandboxStatus::Retiring, Some(purge), SealAnswer::Replayed, (own, own), same);
        let undone = seal_readback(SandboxStatus::Retiring, Some(purge), SealAnswer::Retired(purge), (own, own), same);
        let active = seal_readback(SandboxStatus::Active, Some(purge), SealAnswer::Sealed, (own, own), same);
        let other_seal = seal_readback(SandboxStatus::Retiring, None, SealAnswer::Sealed, (foreign, own), same);
        assert(retired == SealReadback::Retired(purge) && again == SealReadback::Retired(purge) && moved is Corrupt && undated is Corrupt && held is Unchanged && replayed is Unchanged && undone is Corrupt && active is Corrupt && other_seal is Corrupt); // checks seal_readback_rule with repository_failure_client::a_seal_is_read_back_with_its_receipt in repository_failure::a_seal_is_read_back_with_its_receipt
    }

    pub fn a_review_is_confirmed_by_its_own_row<R, E, FO: FnOnce() -> Result<Option<R>, E>, FF: FnOnce() -> Result<Option<R>, E>, FN: FnOnce() -> Result<Option<R>, E>, FE: FnOnce() -> Result<Option<R>, E>, F: Copy + FnOnce(&R, &R) -> bool>(
        expected: &R, own: FO, foreign: FF, missing: FN, unreadable: FE, same: F, Ghost(row): Ghost<R>, Ghost(other): Ghost<R>, Ghost(error): Ghost<E>,
    ) requires own.requires(()), one_late(own), own.ensures((), Ok(Some(row))), foreign.requires(()), one_late(foreign), foreign.ensures((), Ok(Some(other))),
            missing.requires(()), one_late(missing), missing.ensures((), Ok(None)), unreadable.requires(()), one_late(unreadable), unreadable.ensures((), Err(error)),
            same.requires((&row, expected)), one_comparison(same, &row, expected), same.ensures((&row, expected), true),
            same.requires((&other, expected)), one_comparison(same, &other, expected), same.ensures((&other, expected), false),
    {
        let unread = || -> (review: Result<Option<R>, E>) requires false, { Ok(None) };
        let unasked = |stored: &R, expected: &R| -> (same: bool) requires false, { true };
        let bare = review_is_confirmed::<R, E>(None, unread, unasked);
        let confirmed = review_is_confirmed(Some(expected), own, same);
        let replaced = review_is_confirmed(Some(expected), foreign, same);
        let absent = review_is_confirmed(Some(expected), missing, unasked);
        let corrupt = review_is_confirmed(Some(expected), unreadable, unasked);
        assert(bare == Ok::<bool, E>(true) && confirmed == Ok::<bool, E>(true) && replaced == Ok::<bool, E>(false) && absent == Ok::<bool, E>(false) && corrupt == Err::<bool, E>(error)); // checks confirmed_review_rule with repository_failure_client::a_review_is_confirmed_by_its_own_row in repository_failure::a_review_is_confirmed_by_its_own_row
    }

    pub fn an_agent_ends_only_before_its_first_message(owner: &str, sandbox: &str, workspace: &str, operation: &str, agent: &str, task: &str)
    {
        let first = StartingAgent { owner, workspace_owner: owner, sandbox_id: sandbox, workspace_sandbox: sandbox, workspace_id: workspace, failed_workspace: workspace, origin_operation: Some(operation), operation_id: operation, agent_id: agent, recorded_agent: Some(agent), status: AgentStatus::Starting, stop_requested: false, has_no_effects: true };
        let queued = QueuedMessage { state: FirstMessageDelivery::Queued, purpose: Some(MessagePurpose::Task), text: task, attempt: 0, dispatch_generation: 0, was_fenced: false };
        let own = starting_agent_is_unsent(first, Some(queued), Some(task), None, false);
        let ready = starting_agent_is_unsent(StartingAgent { status: AgentStatus::Ready, ..first }, Some(queued), Some(task), None, false);
        let tried = starting_agent_is_unsent(first, Some(QueuedMessage { attempt: 1, ..queued }), Some(task), None, false);
        assert(own && !ready && !tried); // checks unsent_agent_rule with repository_failure_client::an_agent_ends_only_before_its_first_message in repository_failure::only_an_untouched_first_agent_is_ended
    }

    pub fn only_a_running_start_compares_its_agent() {
        let running = MajorOpKind::StartAgent;
        let unused = start_is_unused(running, OpExecPhase::Executing, || -> (never: bool) ensures never, { true });
        let used = start_is_unused(running, OpExecPhase::Executing, || -> (never: bool) ensures !never, { false });
        let fenced = start_is_unused(running, OpExecPhase::FencingRollback, || -> (never: bool) ensures never, { true });
        let paused = start_is_unused(MajorOpKind::PauseSandbox, OpExecPhase::Executing, || -> (never: bool) ensures never, { true });
        assert(unused && !used && !fenced && !paused); // checks unused_start_rule with repository_failure_client::only_a_running_start_compares_its_agent in repository_failure::only_a_running_start_compares_its_agent
    }

    pub fn another_row_keeps_the_hierarchy() {
        let alone = hierarchy_is_alone(false, Some(false));
        let second = hierarchy_is_alone(true, None);
        let left = hierarchy_is_alone(false, Some(true));
        let unread = hierarchy_is_alone(false, None);
        assert(alone && !second && !left && !unread); // checks lone_hierarchy_rule with repository_failure_client::another_row_keeps_the_hierarchy in repository_failure::another_row_keeps_the_hierarchy
    }

    pub fn a_retirement_needs_exclusive_custody() {
        let exclusive = retirement_is_exclusive(true, Some(true), Some(false));
        let foreign = retirement_is_exclusive(false, None, None);
        let moved = retirement_is_exclusive(true, Some(false), None);
        let shared = retirement_is_exclusive(true, Some(true), Some(true));
        let unread = retirement_is_exclusive(true, Some(true), None);
        assert(exclusive && !foreign && !moved && !shared && !unread); // checks exclusive_retirement_rule with repository_failure_client::a_retirement_needs_exclusive_custody in repository_failure::a_retirement_needs_exclusive_custody
    }

    pub fn a_bootstrap_needs_exclusive_custody() {
        let free = Some(false);
        let held = Some(true);
        let exclusive = bootstrap_is_exclusive(true, free, free, free);
        let foreign = bootstrap_is_exclusive(false, free, free, free);
        let shared = bootstrap_is_exclusive(true, held, None, None);
        let agent = bootstrap_is_exclusive(true, free, held, None);
        let tree = bootstrap_is_exclusive(true, free, free, held);
        let no_authority = bootstrap_is_exclusive(true, None, free, free);
        let no_agent = bootstrap_is_exclusive(true, free, None, free);
        let no_tree = bootstrap_is_exclusive(true, free, free, None);
        assert(exclusive && !foreign && !shared && !agent && !tree && !no_authority && !no_agent && !no_tree); // checks exclusive_bootstrap_rule with repository_failure_client::a_bootstrap_needs_exclusive_custody in repository_failure::a_bootstrap_needs_exclusive_custody
    }

    pub fn every_place_is_searched_for_other_work() {
        let last: [bool; 3] = [false, false, true];
        let first: [bool; 3] = [true, false, false];
        let none: [bool; 3] = [false, false, false];
        let begun: [bool; 1] = [false];
        let after = other_work(&last, 3);
        let before = other_work(&first, 3);
        let free = other_work(&none, 3);
        let next = other_work(&begun, 3);
        assert(last@[2] && first@[0]);
        assert(after == OtherWork::Held && before == OtherWork::Held && free == OtherWork::Free && next == OtherWork::Read(1)); // checks other_work_rule with repository_failure_client::every_place_is_searched_for_other_work in repository_failure::every_place_is_searched_for_other_work
    }

    #[allow(unused_imports)]
    use cma_core_store::sandbox_transactions::repository_failure::rules::*;

    /// The same inputs have one answer.
    proof fn allocation_is_unchanged_has_one_answer<R, Call2: FnOnce(&R, &R) -> bool, Call3: FnOnce() -> bool>(
        stored: StoredAllocation<'_, R>, failed: FailedRuntime<'_, R>, same_runtime: Call2, own_profile: Call3, one: bool, other: bool,
    )
        requires
            allocation_is_held(stored, failed) ==> same_runtime.requires((stored.runtime->0, failed.binding))
                && one_comparison(same_runtime, stored.runtime->0, failed.binding),
            asks_profile(stored, failed, same_runtime) ==> own_profile.requires(()) && one_late(own_profile),
            allocation_unchanged_rule(stored, failed, same_runtime, own_profile, one),
            allocation_unchanged_rule(stored, failed, same_runtime, own_profile, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn task_prepared_source_has_one_answer<Call2: FnOnce(&str, &str) -> bool>(
        task: RepositoryTask<'_>, source: PreparedSource<'_>, names_connected: Call2, one: bool, other: bool,
    )
        requires
            asks_connection(task, source) ==> names_connected.requires(((prepared_repository(source)->0).0, task.connected->0.connected))
            && one_name(names_connected, (prepared_repository(source)->0).0, task.connected->0.connected),
            task_source_rule(task, source, names_connected, one),
            task_source_rule(task, source, names_connected, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn bootstrap_workspace_is_own_has_one_answer<Call3: FnOnce() -> bool>(
        owner: &str, sandbox_owner: &str, profile_slot: Option<u16>, own_profile: Call3, one: bool, other: bool,
    )
        requires
            owner@ == sandbox_owner@ && profile_slot == Some(0u16) ==> own_profile.requires(()) && one_late(own_profile),
            own_workspace_rule(owner, sandbox_owner, profile_slot, own_profile, one),
            own_workspace_rule(owner, sandbox_owner, profile_slot, own_profile, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn seal_readback_has_one_answer<'a, R, Call4: FnOnce(&R, &R) -> bool>(
        status: SandboxStatus, purge_after: Option<&'a str>, answer: SealAnswer<'_>, receipts: (&R, &R), same_receipt: Call4, one: SealReadback<'a>, other: SealReadback<'a>,
    )
        requires
            same_receipt.requires((receipts.0, receipts.1)) && one_comparison(same_receipt, receipts.0, receipts.1),
            seal_readback_rule(status, purge_after, answer, receipts, same_receipt, one),
            seal_readback_rule(status, purge_after, answer, receipts, same_receipt, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn review_is_confirmed_has_one_answer<R, E, Call1: FnOnce() -> Result<Option<R>, E>, Call2: FnOnce(&R, &R) -> bool>(
        expected: Option<&R>, stored: Call1, same: Call2, one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            expected is Some ==> stored.requires(()) && one_late(stored),
            forall|review: R| expected is Some && #[trigger] stored.ensures((), Ok(Some(review)))
                ==> same.requires((&review, expected->0)) && one_comparison(same, &review, expected->0),
            confirmed_review_rule(expected, stored, same, one),
            confirmed_review_rule(expected, stored, same, other),
        ensures
            one == other,
    {
    }

    /// The same inputs have one answer.
    proof fn start_is_unused_has_one_answer<Call2: FnOnce() -> bool>(
        kind: MajorOpKind, phase: OpExecPhase, never_dispatched: Call2, one: bool, other: bool,
    )
        requires
            unused_start_answers(kind, phase, never_dispatched),
            unused_start_rule(kind, phase, never_dispatched, one),
            unused_start_rule(kind, phase, never_dispatched, other),
        ensures
            one == other,
    {
    }
}
