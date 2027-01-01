use cma::store::account_erasure::profile_parent_rules::{
    profile_changed, profile_parent, profile_parent_guard, profile_revision_guard, profile_target, ProfileParentAction,
    ProfileTarget,
};
use vstd::prelude::*;

verus! {

fn profile_revision_uses_the_corresponding_parent_and_identity() {
    let revision = profile_target("workspace_profile_revisions");
    let aggregate = profile_target("workspace_profiles");
    let ghost selected = revision matches ProfileTarget::Revision { aggregate, identity_field }
        && aggregate@ == "workspace_profiles"@ && identity_field@ == "profile_id"@;
    let ghost direct = aggregate matches ProfileTarget::Aggregate { collection, identity_field }
        && collection@ == "workspace_profiles"@ && identity_field@ == "_id"@;
    assert(selected && direct); // checks profile_target_rule with profile_revision_uses_the_corresponding_parent_and_identity in store::account_erasure::profile_refs::profile_parent_routes_actual_owner_fence_and_retained_identity
}

fn profile_parent_guard_keeps_the_fence_timestamp() {
    let guard = profile_parent_guard();
    assert(guard@[1]@ == "owner"@ && guard@[5]@ == "account_erasure_fenced"@ && guard@[6]@ == "account_erasure_fenced_at"@); // checks profile_parent_guard_rule with profile_parent_guard_keeps_the_fence_timestamp in store::account_erasure::profile_refs::profile_parent_routes_actual_owner_fence_and_retained_identity
}

fn profile_parent_requires_both_fence_evidence_and_actual_owner() {
    let aggregate = ProfileTarget::Aggregate { collection: "sandbox_profiles", identity_field: "_id" };
    let owner = Some(("subject", "subject"));
    let pending = profile_parent(aggregate, owner, Some(true), false, None, None, Some(4));
    let delete = profile_parent(aggregate, owner, Some(true), true, None, None, Some(4));
    let pin = Some(("sbp_member", "sbp_member"));
    let keep = profile_parent(aggregate, owner, Some(true), true, pin, None, Some(4));
    let foreign = profile_parent(aggregate, None, Some(true), true, None, None, Some(4));
    assert(pending is RequireDrain && delete is DeleteAggregate && keep == (ProfileParentAction::Retire { draft: 5, disable_warmup: true }) && foreign is Preserve); // checks profile_parent_rule with profile_parent_requires_both_fence_evidence_and_actual_owner in store::account_erasure::profile_refs::profile_parent_routes_actual_owner_fence_and_retained_identity
}

fn profile_parent_reports_exactly_one_confirmed_effect() {
    let empty = profile_changed(0);
    let one = profile_changed(1);
    let multiple = profile_changed(2);
    assert(!empty && one && !multiple); // checks profile_changed_rule with profile_parent_reports_exactly_one_confirmed_effect in store::account_erasure::profile_refs::profile_parent_routes_actual_owner_fence_and_retained_identity
}


fn exact_revision_guard_keeps_the_profile_identity_and_stored_record() {
    let fields = profile_revision_guard();
    assert(fields@[0]@ == "_id"@ && fields@[1]@ == "profile_id"@ && fields@[2]@ == "record"@); // checks profile_revision_guard_rule with exact_revision_guard_keeps_the_profile_identity_and_stored_record in store::account_erasure::profile_refs::profile_snapshot_guards_include_the_exact_fence_and_revision_content
}

}
