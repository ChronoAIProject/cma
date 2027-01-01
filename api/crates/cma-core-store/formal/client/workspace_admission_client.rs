use cma_core_store::workspace_admission::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
    pub struct Content { pub revision: u64, pub commands: u64 }

    pub fn a_used_workspace_is_not_fresh(text: &str) {
        let workspace = SubmittedWorkspace {
            origin: AdmissionKind::Trigger, kind: AdmissionKind::Trigger, revision: 1, unclaimed: true,
            operation_fence: None, commit: None, ready_at: None, failure: None, removed_at: None,
        };
        let fresh = admission_is_fresh(workspace);
        let foreign = admission_is_fresh(SubmittedWorkspace { origin: AdmissionKind::Lifecycle, ..workspace });
        let second = admission_is_fresh(SubmittedWorkspace { revision: 2, ..workspace });
        let claimed = admission_is_fresh(SubmittedWorkspace { unclaimed: false, ..workspace });
        let leased = admission_is_fresh(SubmittedWorkspace { operation_fence: Some(1), ..workspace });
        let resolved = admission_is_fresh(SubmittedWorkspace { commit: Some(text), ..workspace });
        let ready = admission_is_fresh(SubmittedWorkspace { ready_at: Some(text), ..workspace });
        let failed = admission_is_fresh(SubmittedWorkspace { failure: Some(text), ..workspace });
        let removed = admission_is_fresh(SubmittedWorkspace { removed_at: Some(text), ..workspace });
        assert(fresh && !foreign && !second && !claimed && !leased && !resolved && !ready && !failed && !removed); // checks fresh_admission_rule as workspace-admission-fresh with workspace_admission_client::a_used_workspace_is_not_fresh in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_manual_admission_repeats_nothing() {
        let manual = earlier_admission(AdmissionKind::Manual, AdmissionKind::Manual);
        let unnamed = earlier_admission(AdmissionKind::Trigger, AdmissionKind::Manual);
        let launched = earlier_admission(AdmissionKind::Trigger, AdmissionKind::Trigger);
        assert(manual is Skip && unnamed is Refuse && launched is Read); // checks earlier_admission_rule as workspace-admission-earlier with workspace_admission_client::a_manual_admission_repeats_nothing in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn another_profile_revision_is_no_repetition(
        id: &str, owner: &str, profile: &str, digest: &str, name: &str, path: &str, other: &str,
    )
        requires other@ != id@, other@ != owner@, other@ != profile@, other@ != digest@, other@ != name@, other@ != path@,
    {
        let first = Content { revision: 3, commands: 1 };
        let second = Content { revision: 3, commands: 2 };
        let equal = |left: &Content, right: &Content| -> (same: bool)
            ensures same <==> *left == *right,
        { left.revision == right.revision && left.commands == right.commands };
        let stored = AdmittedIdentity { id, owner, profile, profile_revision: 3, profile_digest: digest, name, path };
        let same = admission_is_repeated(stored, stored, None::<ReservedWorkspace<Content>>, |left: &Content, right: &Content| -> bool requires false, { true });
        let renamed = admission_is_repeated(AdmittedIdentity { name: other, ..stored }, stored, None::<ReservedWorkspace<Content>>, equal);
        let foreign = admission_is_repeated(AdmittedIdentity { owner: other, ..stored }, stored, None::<ReservedWorkspace<Content>>, equal);
        let profiled = admission_is_repeated(AdmittedIdentity { profile: other, ..stored }, stored, None::<ReservedWorkspace<Content>>, equal);
        let revised = admission_is_repeated(AdmittedIdentity { profile_revision: 4, ..stored }, stored, None::<ReservedWorkspace<Content>>, equal);
        let changed = admission_is_repeated(AdmittedIdentity { profile_digest: other, ..stored }, stored, None::<ReservedWorkspace<Content>>, equal);
        let reserved = admission_is_repeated(stored, stored, Some(ReservedWorkspace { id: id, stored: &first, requested: &first }), equal);
        let edited = admission_is_repeated(stored, stored, Some(ReservedWorkspace { id: id, stored: &second, requested: &first }), equal);
        let replaced = admission_is_repeated(stored, stored, Some(ReservedWorkspace { id: other, stored: &first, requested: &first }), |left: &Content, right: &Content| -> bool requires false, { true });
        let moved = admission_is_repeated(AdmittedIdentity { path: other, ..stored }, stored, Some(ReservedWorkspace { id: id, stored: &first, requested: &first }), equal);
        let retitled = admission_is_repeated(AdmittedIdentity { name: other, ..stored }, stored, Some(ReservedWorkspace { id: id, stored: &first, requested: &first }), equal);
        assert(same && renamed && !foreign && !profiled && !revised && !changed && reserved && !edited && !replaced && !moved && !retitled); // checks repeated_admission_rule as workspace-admission-repeated with workspace_admission_client::another_profile_revision_is_no_repetition in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn an_operation_admits_only_its_own_workspace(operation: &str, other: &str)
        requires other@ != operation@,
    {
        let own = LifecycleOrigin { operation: Some(operation), profile_index: None, sandbox_operation: None };
        let first = LifecycleOrigin { operation: None, profile_index: Some(0), sandbox_operation: Some(operation) };
        let accepted = origin_belongs_to_operation(own, operation);
        let foreign = origin_belongs_to_operation(own, other);
        let created = origin_belongs_to_operation(first, operation);
        let second = origin_belongs_to_operation(LifecycleOrigin { profile_index: Some(1), ..first }, operation);
        let another = origin_belongs_to_operation(first, other);
        let manual = origin_belongs_to_operation(LifecycleOrigin { sandbox_operation: None, ..first }, operation);
        assert(accepted && !foreign && created && !second && !another && !manual); // checks lifecycle_origin_rule as workspace-admission-lifecycle with workspace_admission_client::an_operation_admits_only_its_own_workspace in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_trigger_uses_its_frozen_profile() {
        let trigger = published_profile_is_read(AdmissionKind::Trigger);
        let manual = published_profile_is_read(AdmissionKind::Manual);
        assert(!trigger && manual); // checks published_profile_rule as workspace-admission-published with workspace_admission_client::a_trigger_uses_its_frozen_profile in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_held_name_is_not_free() {
        let free = name_is_free(None);
        let held = name_is_free(Some(()));
        assert(free && !held); // checks free_name_rule as workspace-admission-name with workspace_admission_client::a_held_name_is_not_free in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_full_sandbox_refuses_another_workspace() {
        let below = workspace_limit_refusal(15, 16);
        let full = workspace_limit_refusal(16, 16);
        let many = workspace_limit_refusal(300, 16);
        assert(below is None && full == Some(16u8) && many == Some(255u8)); // checks workspace_limit_rule as workspace-admission-limit with workspace_admission_client::a_full_sandbox_refuses_another_workspace in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn only_a_paused_sandbox_is_revived() {
        let profile = parent_effect(AdmissionKind::Profile, SandboxStatus::Paused, 1u8, 2u8);
        let revived = parent_effect(AdmissionKind::Trigger, SandboxStatus::Paused, 1u8, 2u8);
        let active = parent_effect(AdmissionKind::Manual, SandboxStatus::Active, 1u8, 2u8);
        assert(profile is Keep && revived == ParentEffect::Revive(1u8) && active == ParentEffect::RecordActivity(2u8)); // checks parent_effect_rule as workspace-admission-parent with workspace_admission_client::only_a_paused_sandbox_is_revived in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_duplicate_is_never_retried() {
        let duplicate = insert_failure(true, true);
        let transient = insert_failure(false, true);
        let other = insert_failure(false, false);
        assert(duplicate is Duplicate && transient is Retry && other is Driver); // checks insert_failure_rule as workspace-admission-insert with workspace_admission_client::a_duplicate_is_never_retried in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_missing_event_is_no_commit() {
        let complete = admission_is_committed(true, Some(()), None);
        let revived = admission_is_committed(true, Some(()), Some(Some(())));
        let replaced = admission_is_committed(false, Some(()), None);
        let silent = admission_is_committed(true, None, None);
        let asleep = admission_is_committed(true, Some(()), Some(None));
        assert(complete && revived && !replaced && !silent && !asleep); // checks committed_admission_rule as workspace-admission-committed with workspace_admission_client::a_missing_event_is_no_commit in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn every_admission_has_one_kind() {
        let manual = kind_of(false, false, false);
        let profile = kind_of(true, false, false);
        let trigger = kind_of(false, true, false);
        let lifecycle = kind_of(false, false, true);
        assert(manual is Manual && profile is Profile && trigger is Trigger && lifecycle is Lifecycle); // checks admission_kind_rule as workspace-admission-kind with workspace_admission_client::every_admission_has_one_kind in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn only_a_published_revision_goes_without_its_frozen_profile() {
        let free = profile_check(false, AdmissionKind::Trigger, None);
        let trigger = profile_check(true, AdmissionKind::Trigger, Some(true));
        let unread = profile_check(true, AdmissionKind::Manual, None);
        let published = profile_check(true, AdmissionKind::Manual, Some(true));
        let withdrawn = profile_check(true, AdmissionKind::Manual, Some(false));
        assert(free is Accepted && trigger is RequireFrozen && unread is ReadPublished && published is Accepted && withdrawn is RequireFrozen); // checks profile_check_rule as workspace-admission-profile with workspace_admission_client::only_a_published_revision_goes_without_its_frozen_profile in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
    }

    pub fn a_changed_workspace_is_not_the_admitted_one() {
        let expected = Content { revision: 1, commands: 1 };
        let changed = Content { revision: 2, commands: 1 };
        let equal = |left: &Content, right: &Content| -> (same: bool)
            ensures same <==> *left == *right,
        { left.revision == right.revision && left.commands == right.commands };
        let exact = stored_workspace_is_exact(Some(&expected), &expected, equal);
        let other = stored_workspace_is_exact(Some(&changed), &expected, equal);
        let missing = stored_workspace_is_exact(None, &expected, |left: &Content, right: &Content| -> bool requires false, { true });
        assert(exact && !other && !missing); // checks stored_workspace_rule as workspace-admission-stored with workspace_admission_client::a_changed_workspace_is_not_the_admitted_one in workspace_admission::an_admission_is_repeated_and_found_again_only_when_it_is_the_same
    }

    /// The same two admissions have one answer.
    proof fn a_repetition_has_one_answer<'a, P, F: Fn(&'a P, &'a P) -> bool>(
        stored: AdmittedIdentity<'_>, requested: AdmittedIdentity<'_>, reserved: Option<ReservedWorkspace<'a, P>>, same_profile: F, one: bool, other: bool,
    )
        requires
            reserved_profile_answers(stored, requested, reserved, same_profile),
            repeated_admission_rule(stored, requested, reserved, same_profile, one),
            repeated_admission_rule(stored, requested, reserved, same_profile, other),
        ensures
            one == other,
    {
    }

    /// The same stored Workspace has one answer.
    proof fn a_stored_workspace_has_one_answer<'a, W, F: Fn(&'a W, &'a W) -> bool>(
        stored: Option<&'a W>, expected: &'a W, equal: F, one: bool, other: bool,
    )
        requires
            stored_workspace_answers(stored, expected, equal),
            stored_workspace_rule(stored, expected, equal, one),
            stored_workspace_rule(stored, expected, equal, other),
        ensures
            one == other,
    {
    }

pub fn a_revival_notifies_its_sandbox_before_its_workspace() {
    let replay = committed_workspace_notices(CommittedWorkspace::Existing(7u8));
    let fresh = committed_workspace_notices(CommittedWorkspace::Created { workspace: 9u8, revived: false });
    let revived = committed_workspace_notices(CommittedWorkspace::Created { workspace: 11u8, revived: true });
    assert(replay.0 == 7u8 && !replay.1 && replay.2@[0] is None && replay.2@[1] is None && fresh.0 == 9u8 && fresh.1 && fresh.2@[0] is None && fresh.2@[1] == Some(WorkspaceNotice::Workspace) && revived.0 == 11u8 && revived.1 && revived.2@[0] == Some(WorkspaceNotice::Sandbox) && revived.2@[1] == Some(WorkspaceNotice::Workspace)); // checks committed_workspace_notice_rule with workspace_admission_client::a_revival_notifies_its_sandbox_before_its_workspace in workspace_admission::only_new_workspaces_notify_and_revivals_notify_the_sandbox_first
}

}
