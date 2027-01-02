use cma_core_store::sandbox_transactions::workspace_repository_failure_rules::{
    LifecycleBehavior, RepositoryPublicationOutcome, uses_repository_profile,
    FailedMessageObservation, repository_failed_message,
    OtherAuthorityCollection, OtherAuthorityFilter, OtherAuthorityNext,
    repository_authority_filter, repository_authority_next, repository_authority_binding_veto,
    exclusive_bootstrap_next, ExclusiveBootstrapObservation, ExclusiveBootstrapNext,
    agent_failed_before_dispatch, allocation_is_unchanged, bootstrap_children, bootstrap_parent_is_idle, bootstrap_workspace_is_own, confirming_purge, failure_is_published,
    first_message_is_unsent, hierarchy_is_unreserved, initial_preparation_failed, is_original_allocation, is_repository_failure, names_repository, one_comparison, one_late, one_name,
    review_is_confirmed, row_is_held, seal_is_new, seal_readback, start_is_running, starting_agent_is_own, task_prepared_source, worktree_is_empty,
    worktree_is_removed, BootstrapParent, ChildWorktree, ConnectedSource, FailedAgent, FailedBootstrap, FailedMessage, FailedPreparation, FailedRuntime, MessagePurpose,
    PreparedSource, PublicSource, QueuedMessage, RepositoryTask, SealAnswer, SealReadback, StartingAgent, StoredAllocation, REPOSITORY_CLASS,
};
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use cma_sandbox_domain::lease::MajorOpKind;
use cma_sandbox_domain::status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus};
use cma_sandbox_domain::OpExecPhase;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
    pub fn only_a_legacy_task_has_no_profile() {
        let legacy = uses_repository_profile(LifecycleBehavior::Legacy);
        let prompt = uses_repository_profile(LifecycleBehavior::PromptRepository);
        let managed = uses_repository_profile(LifecycleBehavior::ManagedRepository);
        let choice = uses_repository_profile(LifecycleBehavior::RepositoryChoice);
        let public = uses_repository_profile(LifecycleBehavior::PublicRepository);
        assert(!legacy && prompt && managed && choice && public); // checks repository_profile_rule with workspace_repository_failure_rules_client::only_a_legacy_task_has_no_profile in workspace_repository_failure_rules::only_a_legacy_task_has_no_profile
    }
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
        assert(whole && named && !cut && !other); // checks repository_class_rule with workspace_repository_failure_rules_client::only_the_whole_prefix_names_a_repository_failure in workspace_repository_failure_rules::only_a_class_with_the_whole_prefix_is_a_repository_failure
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
        assert(ends && public && !other && !ready && !later && !used && !second && !manual && !empty && !running); // checks initial_failure_rule with workspace_repository_failure_rules_client::only_a_first_repository_failure_ends_the_sandbox in workspace_repository_failure_rules::only_a_first_repository_failure_ends_the_sandbox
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
        assert(held && creating && claiming && !sold && !moved && !paused && !pausing && !fencing && !reserved && !stopped && !newer && !rotated && !shared && !unbound && !older && !replaced && !edited); // checks allocation_unchanged_rule with workspace_repository_failure_rules_client::a_changed_sandbox_is_kept in workspace_repository_failure_rules::a_changed_sandbox_is_kept
    }

    pub fn an_unrecorded_sandbox_must_be_the_only_one(sandbox: &str, other: &str) requires other@ != sandbox@,
    {
        let own = is_original_allocation(Some(sandbox), sandbox, None);
        let foreign = is_original_allocation(Some(other), sandbox, Some(false));
        let only = is_original_allocation(None, sandbox, Some(false));
        let second = is_original_allocation(None, sandbox, Some(true));
        let unknown = is_original_allocation(None, sandbox, None);
        assert(own && !foreign && only && !second && !unknown); // checks original_allocation_rule with workspace_repository_failure_rules_client::an_unrecorded_sandbox_must_be_the_only_one in workspace_repository_failure_rules::an_unrecorded_sandbox_must_be_the_only_one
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
        assert(pinned && choice && !elsewhere && !newer && !prompted && !shared && !borrowed && !bare && !empty && own && !renamed && !taken && !stray && !behind && !unpinned && !silent && resolved && branch && head && !unresolved && !unnamed && !replaced && !quiet && !legacy); // checks task_source_rule with workspace_repository_failure_rules_client::a_task_owns_the_source_it_asked_for in workspace_repository_failure_rules::a_task_owns_the_source_it_asked_for
    }

    pub fn a_recorded_agent_or_a_left_worktree_keeps_the_sandbox() {
        let free = hierarchy_is_unreserved(false, Some(false));
        let recorded = hierarchy_is_unreserved(true, None);
        let left = hierarchy_is_unreserved(false, Some(true));
        let unread = hierarchy_is_unreserved(false, None);
        assert(free && !recorded && !left && !unread); // checks unreserved_rule with workspace_repository_failure_rules_client::a_recorded_agent_or_a_left_worktree_keeps_the_sandbox in workspace_repository_failure_rules::a_recorded_agent_or_a_left_worktree_keeps_the_sandbox
    }

    pub fn only_a_running_first_start_is_ended() {
        let starting = start_is_running(MajorOpKind::StartAgent, OpExecPhase::Executing);
        let fencing = start_is_running(MajorOpKind::StartAgent, OpExecPhase::FencingRollback);
        let other = start_is_running(MajorOpKind::PauseSandbox, OpExecPhase::Executing);
        assert(starting && !fencing && !other); // checks running_start_rule with workspace_repository_failure_rules_client::only_a_running_first_start_is_ended in workspace_repository_failure_rules::only_a_running_first_start_is_ended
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
        assert(own && unrecorded && !second && !sold && !moved && !strayed && !foreign && !manual && !ready && !stopping && !used); // checks starting_agent_rule with workspace_repository_failure_rules_client::only_an_untouched_first_agent_is_ended in workspace_repository_failure_rules::only_an_untouched_first_agent_is_ended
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
        assert(own && !edited && !mislabelled && prepared && !private && !unknown && !unlike && !unnamed && !sent && !failed && !tried && !admitted && !fenced && !missing); // checks unsent_message_rule with workspace_repository_failure_rules_client::only_the_asked_and_unsent_message_is_ended in workspace_repository_failure_rules::only_the_asked_and_unsent_message_is_ended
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
        assert(empty && !sold && !moved && !strayed && !foreign && !detached && !ready && !filled); // checks empty_worktree_rule with workspace_repository_failure_rules_client::only_an_empty_worktree_is_ended in workspace_repository_failure_rules::only_an_empty_worktree_is_ended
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
        assert(removed && !sold && !moved && !strayed && !foreign && !detached && !present && filled); // checks removed_worktree_rule with workspace_repository_failure_rules_client::a_failed_start_has_removed_its_worktree in workspace_repository_failure_rules::a_failed_start_has_removed_its_worktree
    }

    pub fn a_changed_row_is_not_written() {
        let held = row_is_held(1);
        let gone = row_is_held(0);
        let several = row_is_held(2);
        assert(held && !gone && !several); // checks held_row_rule with workspace_repository_failure_rules_client::a_changed_row_is_not_written in workspace_repository_failure_rules::a_changed_row_is_not_written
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
        assert(own == Some((sandbox, agent)) && sold is None && shared is None && borrowed is None && homeless is None && bare is None); // checks bootstrap_children_rule with workspace_repository_failure_rules_client::a_failed_start_names_its_own_children in workspace_repository_failure_rules::a_failed_start_names_its_own_children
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
        assert(own && !mute && !running && !talking && !turning && !working && !waiting && !ready && !silent && !starting && !sold && !foreign && !manual && !moved && !second && !queued && !held && !tried && !damaged && !unlike && !unnamed); // checks failed_agent_rule with workspace_repository_failure_rules_client::only_an_agent_that_never_ran_is_ended in workspace_repository_failure_rules::only_an_agent_that_never_ran_is_ended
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
        assert(idle && !foreign && !manual && !busy && !reserved && !shared && !empty); // checks idle_parent_rule with workspace_repository_failure_rules_client::a_busy_or_shared_sandbox_is_kept in workspace_repository_failure_rules::a_busy_or_shared_sandbox_is_kept
    }

    pub fn only_the_first_profile_workspace_is_ended<F: FnOnce() -> bool, G: FnOnce() -> bool>(owner: &str, other: &str, same: F, changed: G) requires other@ != owner@, same.requires(()), one_late(same), same.ensures((), true), changed.requires(()), one_late(changed), changed.ensures((), false),
    {
        let unasked = || -> (own: bool) requires false, { true };
        let own = bootstrap_workspace_is_own(owner, owner, Some(0), same);
        let edited = bootstrap_workspace_is_own(owner, owner, Some(0), changed);
        let sold = bootstrap_workspace_is_own(other, owner, Some(0), unasked);
        let second = bootstrap_workspace_is_own(owner, owner, Some(1), unasked);
        let manual = bootstrap_workspace_is_own(owner, owner, None, unasked);
        assert(own && !edited && !sold && !second && !manual); // checks own_workspace_rule with workspace_repository_failure_rules_client::only_the_first_profile_workspace_is_ended in workspace_repository_failure_rules::only_the_first_profile_workspace_is_ended
    }

    pub fn only_a_new_seal_ends_the_task(purge: &str) {
        let sealed = seal_is_new(SealAnswer::Sealed);
        let replayed = seal_is_new(SealAnswer::Replayed);
        let retired = seal_is_new(SealAnswer::Retired(purge));
        assert(sealed && !replayed && !retired); // checks new_seal_rule with workspace_repository_failure_rules_client::only_a_new_seal_ends_the_task in workspace_repository_failure_rules::only_a_new_seal_ends_the_task
    }

    pub fn a_refused_failure_is_not_published() {
        let applied = failure_is_published(RepositoryPublicationOutcome::Applied);
        let stale = failure_is_published(RepositoryPublicationOutcome::StaleFence);
        assert(applied && !stale); // checks published_failure_rule with workspace_repository_failure_rules_client::a_refused_failure_is_not_published in workspace_repository_failure_rules::a_refused_failure_is_not_published
    }

    pub fn a_retired_answer_names_its_purge(purge: &str) {
        let retired = confirming_purge(SealAnswer::Retired(purge));
        let sealed = confirming_purge(SealAnswer::Sealed);
        let replayed = confirming_purge(SealAnswer::Replayed);
        assert(retired == Some(purge) && sealed is None && replayed is None); // checks confirming_purge_rule with workspace_repository_failure_rules_client::a_retired_answer_names_its_purge in workspace_repository_failure_rules::a_retired_answer_names_its_purge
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
        assert(retired == SealReadback::Retired(purge) && again == SealReadback::Retired(purge) && moved is Corrupt && undated is Corrupt && held is Unchanged && replayed is Unchanged && undone is Corrupt && active is Corrupt && other_seal is Corrupt); // checks seal_readback_rule with workspace_repository_failure_rules_client::a_seal_is_read_back_with_its_receipt in workspace_repository_failure_rules::a_seal_is_read_back_with_its_receipt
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
        assert(bare == Ok::<bool, E>(true) && confirmed == Ok::<bool, E>(true) && replaced == Ok::<bool, E>(false) && absent == Ok::<bool, E>(false) && corrupt == Err::<bool, E>(error)); // checks confirmed_review_rule with workspace_repository_failure_rules_client::a_review_is_confirmed_by_its_own_row in workspace_repository_failure_rules::a_review_is_confirmed_by_its_own_row
    }
    pub fn every_authority_collection_has_its_exact_filter(sandbox: &str, workspace: &str, foreign: &str)
        requires foreign@ != sandbox@,
    {
        use OtherAuthorityCollection as Collection;
        let workspace_filter = repository_authority_filter(Collection::Workspaces, sandbox, workspace);
        let binding = repository_authority_filter(Collection::ProviderBindings, sandbox, workspace);
        let shares = repository_authority_filter(Collection::ResourceShares, sandbox, workspace);
        let sessions = repository_authority_filter(Collection::SandboxSessions, sandbox, workspace);
        let reuse = repository_authority_filter(Collection::AgentReuseBindings, sandbox, workspace);
        let warm = repository_authority_filter(Collection::WarmSandboxes, sandbox, workspace);
        let prepared = repository_authority_filter(Collection::NativePrepared, sandbox, workspace);
        assert((workspace_filter matches OtherAuthorityFilter::OtherWorkspace { sandbox: named, workspace: excluded, sandbox_field, id_field } && named@ == sandbox@ && excluded@ == workspace@ && sandbox_field@ == "sandbox_id"@ && id_field@ == "_id"@) && (binding matches OtherAuthorityFilter::BindingEither { sandbox: named, nested_field, legacy_field } && named@ == sandbox@ && nested_field@ == "record.sandbox_id"@ && legacy_field@ == "sandbox_id"@) && (shares matches OtherAuthorityFilter::Named { sandbox: named, field } && named@ == sandbox@ && field@ == "sandbox_id"@) && (sessions matches OtherAuthorityFilter::Named { sandbox: named, field } && named@ == sandbox@ && field@ == "sandbox_id"@) && (reuse matches OtherAuthorityFilter::Named { sandbox: named, field } && named@ == sandbox@ && field@ == "sandbox_id"@) && (warm matches OtherAuthorityFilter::Named { sandbox: named, field } && named@ == sandbox@ && field@ == "_id"@) && (prepared matches OtherAuthorityFilter::Named { sandbox: named, field } && named@ == sandbox@ && field@ == "_id"@)); // checks repository_authority_filter_result with workspace_repository_failure_rules_client::every_authority_collection_has_its_exact_filter in workspace_repository_failure_rules::every_authority_collection_has_its_exact_filter
        assert(repository_authority_binding_veto(binding, Some(sandbox), None));
        assert(repository_authority_binding_veto(binding, None, Some(sandbox)));
        assert(repository_authority_binding_veto(binding, Some(sandbox), Some(foreign)));
        assert(repository_authority_binding_veto(binding, Some(foreign), Some(sandbox)));
        assert(!repository_authority_binding_veto(binding, Some(foreign), Some(foreign)));
        assert(!repository_authority_binding_veto(binding, None, None));
    }

    pub fn first_other_authority_vetoes_all_later_queries(collection: OtherAuthorityCollection) {
        use OtherAuthorityCollection as Collection;
        let hit = repository_authority_next::<u64,u64>(collection, Ok(Some(19)));
        let failed = repository_authority_next::<u64,u64>(collection, Err(27));
        let workspace = repository_authority_next::<u64,u64>(Collection::Workspaces, Ok(None));
        let binding = repository_authority_next::<u64,u64>(Collection::ProviderBindings, Ok(None));
        let shares = repository_authority_next::<u64,u64>(Collection::ResourceShares, Ok(None));
        let sessions = repository_authority_next::<u64,u64>(Collection::SandboxSessions, Ok(None));
        let reuse = repository_authority_next::<u64,u64>(Collection::AgentReuseBindings, Ok(None));
        let warm = repository_authority_next::<u64,u64>(Collection::WarmSandboxes, Ok(None));
        let prepared = repository_authority_next::<u64,u64>(Collection::NativePrepared, Ok(None));
        assert(hit is Veto && failed == OtherAuthorityNext::Failed(27) && workspace == OtherAuthorityNext::Read(Collection::ProviderBindings) && binding == OtherAuthorityNext::Read(Collection::ResourceShares) && shares == OtherAuthorityNext::Read(Collection::SandboxSessions) && sessions == OtherAuthorityNext::Read(Collection::AgentReuseBindings) && reuse == OtherAuthorityNext::Read(Collection::WarmSandboxes) && warm == OtherAuthorityNext::Read(Collection::NativePrepared) && prepared is Clear); // checks repository_authority_next_result with workspace_repository_failure_rules_client::first_other_authority_vetoes_all_later_queries in workspace_repository_failure_rules::first_other_authority_vetoes_all_later_queries
    }

    pub fn exclusive_bootstrap_preserves_each_original_gate<F: FnOnce() -> bool>(owner: &str, sandbox: &str, agent: &str, operation: &str, workspace: &str, other: &str, same: F)
        requires other@ != owner@, other@ != agent@, same.requires(()), one_late(same), same.ensures((), true),
    {
        use ExclusiveBootstrapObservation as Observation;
        use ExclusiveBootstrapNext as Next;
        let loaded = exclusive_bootstrap_next(Observation::<u64,u64,F>::OperationRead(Ok(Some(7))));
        let missing = exclusive_bootstrap_next(Observation::<u64,u64,F>::OperationRead(Ok(None)));
        let driver = exclusive_bootstrap_next(Observation::<u64,u64,F>::OperationRead(Err(19)));
        let children = FailedBootstrap { owner, operation_owner: owner, names_sandbox: false, names_workspace: false, sandbox_id: Some(sandbox), agent_id: Some(agent) };
        let selected = exclusive_bootstrap_next(Observation::<u64,u64,F>::Children(children));
        let foreign = exclusive_bootstrap_next(Observation::<u64,u64,F>::Children(FailedBootstrap { operation_owner: other, ..children }));
        let purged = exclusive_bootstrap_next(Observation::<u64,u64,F>::AgentRead(Ok(Some(11))));
        let not_purged = exclusive_bootstrap_next(Observation::<u64,u64,F>::AgentRead(Ok(None)));
        let failed = FailedAgent { origin_operation: Some(operation), operation_id: operation, owner, operation_owner: owner, sandbox_id: sandbox, recorded_sandbox: Some(sandbox), agent_id: agent, recorded_agent: Some(agent), status: AgentStatus::Failed, has_failure: true, was_ready: false, has_generation: false, has_conversation: false, has_turn: false, has_operation: false, has_queue: false };
        let first = FailedMessage { state: FirstMessageDelivery::Failed, attempt: 0, is_valid: true, code: Some("agent_startup_failed") };
        let read_parent = exclusive_bootstrap_next(Observation::<u64,u64,F>::Agent { agent: failed, first: Some(first) });
        let sent = exclusive_bootstrap_next(Observation::<u64,u64,F>::Agent { agent: FailedAgent { has_turn: true, ..failed }, first: Some(first) });
        let loaded_parent = exclusive_bootstrap_next(Observation::<u64,u64,F>::ParentRead(Ok(Some(13))));
        let no_parent = exclusive_bootstrap_next(Observation::<u64,u64,F>::ParentRead(Ok(None)));
        let parent = BootstrapParent { origin_operation: Some(operation), operation_id: operation, has_operation: false, provision_reserved: false, workspace_profiles: 1 };
        let read_workspace = exclusive_bootstrap_next(Observation::<u64,u64,F>::Parent(parent));
        let shared = exclusive_bootstrap_next(Observation::<u64,u64,F>::Parent(BootstrapParent { workspace_profiles: 2, ..parent }));
        let loaded_workspace = exclusive_bootstrap_next(Observation::<u64,u64,F>::WorkspaceRead(Ok(Some(17))));
        let no_workspace = exclusive_bootstrap_next(Observation::<u64,u64,F>::WorkspaceRead(Ok(None)));
        let read_other = exclusive_bootstrap_next(Observation::<u64,u64,F>::Workspace { owner, sandbox_owner: owner, profile_slot: Some(0), own_profile: same });
        let unasked = || -> (own: bool) requires false, { true };
        let sold = exclusive_bootstrap_next(Observation::<u64,u64,_>::Workspace { owner: other, sandbox_owner: owner, profile_slot: Some(0), own_profile: unasked });
        let other_absent = exclusive_bootstrap_next(Observation::<u64,u64,F>::OtherAuthority(Ok(false)));
        let other_present = exclusive_bootstrap_next(Observation::<u64,u64,F>::OtherAuthority(Ok(true)));
        let other_error = exclusive_bootstrap_next(Observation::<u64,u64,F>::OtherAuthority(Err(23)));
        let no_sibling_agent = exclusive_bootstrap_next(Observation::<u64,u64,F>::SiblingAgent(Ok(None)));
        let sibling_agent = exclusive_bootstrap_next(Observation::<u64,u64,F>::SiblingAgent(Ok(Some(29))));
        let no_sibling_tree = exclusive_bootstrap_next(Observation::<u64,u64,F>::SiblingWorktree(Ok(None)));
        let sibling_tree = exclusive_bootstrap_next(Observation::<u64,u64,F>::SiblingWorktree(Ok(Some(31))));
        let sibling_error = exclusive_bootstrap_next(Observation::<u64,u64,F>::SiblingWorktree(Err(37)));
        let final_tree = exclusive_bootstrap_next(Observation::<u64,u64,F>::WorktreeRead(Ok(Some(41))));
        let tree_missing = exclusive_bootstrap_next(Observation::<u64,u64,F>::WorktreeRead(Ok(None)));
        let child = ChildWorktree { owner, parent_owner: owner, sandbox_id: sandbox, parent_id: sandbox, workspace_id: workspace, parent_workspace: workspace, agent: Some(agent), agent_id: agent, status: WorktreeStatus::Removed, base_commit: "" };
        let retire = exclusive_bootstrap_next(Observation::<u64,u64,F>::Worktree(child));
        let creating = exclusive_bootstrap_next(Observation::<u64,u64,F>::Worktree(ChildWorktree { status: WorktreeStatus::Creating, ..child }));
        let replaced = exclusive_bootstrap_next(Observation::<u64,u64,F>::Worktree(ChildWorktree { agent: Some(other), ..child }));
        assert(loaded == Next::CheckOperation(7) && missing is MissingOperation && driver == Next::Failed(19) && selected == Next::ReadPurgedAgent { sandbox, agent } && foreign is Refuse && purged == Next::CheckAgent(11) && not_purged is Refuse && read_parent is ReadParent && sent is Refuse && loaded_parent == Next::CheckParent(13) && no_parent is Refuse && read_workspace is ReadWorkspace && shared is Refuse && loaded_workspace == Next::CheckWorkspace(17) && no_workspace is Refuse && read_other is ReadOtherAuthority && sold is Refuse && other_absent is ReadSiblingAgent && other_present is Refuse && other_error == Next::Failed(23) && no_sibling_agent is ReadSiblingWorktree && sibling_agent is Refuse && no_sibling_tree is ReadWorktree && sibling_tree is Refuse && sibling_error == Next::Failed(37) && final_tree == Next::CheckWorktree(41) && tree_missing is Refuse && retire is Retire && creating is Refuse && replaced is Refuse); // checks exclusive_bootstrap_next_result with workspace_repository_failure_rules_client::exclusive_bootstrap_preserves_each_original_gate in workspace_repository_failure_rules::exclusive_bootstrap_preserves_each_original_gate
    }


    pub fn check_repository_failed_message(code: &str) {
        let absent = repository_failed_message::<u64>(None);
        let accepted = repository_failed_message::<u64>(Some(FailedMessageObservation { state: FirstMessageDelivery::Failed, attempt: 0, validation: Ok(()), code: Some(code) }));
        let refused = repository_failed_message::<u64>(Some(FailedMessageObservation { state: FirstMessageDelivery::Failed, attempt: 0, validation: Err(9), code: Some(code) }));
        let queued = repository_failed_message::<u64>(Some(FailedMessageObservation { state: FirstMessageDelivery::Queued, attempt: 7, validation: Ok(()), code: None }));
        assert(absent is None && (accepted matches Some(message) && message.state is Failed && message.attempt == 0 && message.is_valid && message.code == Some(code)) && (refused matches Some(message) && message.state is Failed && message.attempt == 0 && !message.is_valid && message.code == Some(code)) && (queued matches Some(message) && message.state is Queued && message.attempt == 7 && message.is_valid && message.code is None)); // checks repository_failed_message_rule with workspace_repository_failure_rules_client::check_repository_failed_message in workspace_repository_failure_rules::failed_message_keeps_actual_validator_and_fields
    }

}
