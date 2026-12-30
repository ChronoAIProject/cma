use cma_core_store::conversation_admission::rules::{
    commit_admission, execution_probe, fences_current, parent_authority, parent_read, CommitAdmission,
    ParentAuthority, ParentRead,
};
use vstd::prelude::*;

verus! {
    fn check_supplied_fences(settings: Option<bool>, execution: Option<bool>, trigger: Option<bool>) {
        let expired_trigger = fences_current(Some(true), None, Some(false));
        assert(!expired_trigger); // checks conversation_fences_rule with conversation_admission_client::check_supplied_fences in conversation_admission::all_present_fences_must_confirm_authority
        let absent = fences_current(None, None, None);
        assert(absent);
        let result = fences_current(settings, execution, trigger);
        if result {
            assert(settings != Some(false) && execution != Some(false) && trigger != Some(false));
        }
    }

    fn check_commit_plan(current: bool, claimed: bool, sends: bool, owner: Option<bool>) {
        let expired_authority_and_owner = commit_admission(false, true, true, Some(false));
        assert(expired_authority_and_owner == CommitAdmission::RefuseAuthorization); // checks conversation_commit_rule with conversation_admission_client::check_commit_plan in conversation_admission::authorization_is_recorded_before_abort_and_lease_renewal_is_retryable
        let expired_owner = commit_admission(true, true, true, Some(false));
        assert(expired_owner == CommitAdmission::RequireRenewal);
        let no_owner = commit_admission(true, true, true, None);
        assert(no_owner == CommitAdmission::Proceed);
        if matches!(commit_admission(current, claimed, sends, owner), CommitAdmission::RequireRenewal) {
            assert(current && claimed && sends && owner == Some(false));
        }
    }

    fn check_probe(target: Option<u64>, guard: bool) {
        let no_guard = execution_probe(Some(41u64), false);
        assert(no_guard.is_none()); // checks conversation_probe_rule with conversation_admission_client::check_probe in conversation_admission::execution_snapshot_requires_a_guarded_parent
        let exact = execution_probe(Some(41u64), true);
        assert(exact == Some(41u64));
        if let Some(observed) = execution_probe(target, guard) {
            assert(guard && target == Some(observed));
        }
    }

    fn check_parent(guard: Option<&str>, snapshot: Option<(&str, u64)>) {
        proof! { reveal_strlit("guard"); reveal_strlit("other"); }
        let owned = parent_read(Some("guard"), Some(("guard", 42u64)));
        match owned {
            ParentRead::Reuse(value) => assert(value == 42),
            _ => assert(false), // checks conversation_parent_rule with conversation_admission_client::check_parent in conversation_admission::foreign_execution_snapshot_requires_direct_guarded_read
        }
        let foreign = parent_read(Some("guard"), Some(("other", 42u64)));
        match foreign {
            ParentRead::Read(id) => assert(id@ == "guard"@),
            _ => assert(false),
        }
        if let ParentRead::Reuse(value) = parent_read(guard, snapshot) {
            assert(guard.is_some() && snapshot.is_some());
            assert(guard.unwrap()@ == snapshot.unwrap().0@ && value == snapshot.unwrap().1);
        }
    }

    fn check_authority(settings: Option<u64>, execution: Option<u64>, claim: bool, trigger: bool) {
        let both = parent_authority(Some(17u64), Some(23u64), true, false);
        assert(both == ParentAuthority::Settings(17)); // checks conversation_parent_authority_rule with conversation_admission_client::check_authority in conversation_admission::parent_authority_prefers_explicit_fences_before_personal_policy
        let trigger_claim = parent_authority::<u64, u64>(None, None, true, true);
        assert(trigger_claim == ParentAuthority::None);
        let result = parent_authority(settings, execution, claim, trigger);
        if matches!(result, ParentAuthority::PersonalOwner) {
            assert(settings.is_none() && execution.is_none() && claim && !trigger);
        }
    }
}
