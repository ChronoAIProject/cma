use cma_core_store::workspace_admission::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {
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
        let stored = AdmittedIdentity { id, owner, profile, profile_revision: 3, profile_digest: digest, name, path };
        let same = admission_is_repeated(stored, stored, None);
        let renamed = admission_is_repeated(AdmittedIdentity { name: other, ..stored }, stored, None);
        let foreign = admission_is_repeated(AdmittedIdentity { owner: other, ..stored }, stored, None);
        let profiled = admission_is_repeated(AdmittedIdentity { profile: other, ..stored }, stored, None);
        let revised = admission_is_repeated(AdmittedIdentity { profile_revision: 4, ..stored }, stored, None);
        let changed = admission_is_repeated(AdmittedIdentity { profile_digest: other, ..stored }, stored, None);
        let reserved = admission_is_repeated(stored, stored, Some((id, true)));
        let edited = admission_is_repeated(stored, stored, Some((id, false)));
        let replaced = admission_is_repeated(stored, stored, Some((other, true)));
        let moved = admission_is_repeated(AdmittedIdentity { path: other, ..stored }, stored, Some((id, true)));
        let retitled = admission_is_repeated(AdmittedIdentity { name: other, ..stored }, stored, Some((id, true)));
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
        let profile = parent_effect(AdmissionKind::Profile, SandboxStatus::Paused);
        let revived = parent_effect(AdmissionKind::Trigger, SandboxStatus::Paused);
        let active = parent_effect(AdmissionKind::Manual, SandboxStatus::Active);
        assert(profile is Keep && revived == ParentEffect::Revive(CreationCause::Trigger) && active == ParentEffect::RecordActivity(CreationCause::Workspace)); // checks parent_effect_rule as workspace-admission-parent with workspace_admission_client::only_a_paused_sandbox_is_revived in workspace_admission::admission_rules_bind_the_origin_and_the_sandbox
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
}
