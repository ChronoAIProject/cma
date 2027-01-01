verus! {

pub open spec fn profile_target_rule(collection: &str, result: ProfileTarget<'_>) -> bool {
    match result {
        ProfileTarget::Revision { aggregate, identity_field } => {
            &&& identity_field@ == "profile_id"@
            &&& ((collection@, aggregate@) == ("sandbox_profile_revisions"@, "sandbox_profiles"@) ||
                (collection@, aggregate@) == ("workspace_profile_revisions"@, "workspace_profiles"@) ||
                (collection@, aggregate@) == ("agent_profile_revisions"@, "agent_profiles"@))
        },
        ProfileTarget::Aggregate { collection: observed, identity_field } => {
            &&& observed@ == collection@
            &&& identity_field@ == "_id"@
            &&& collection@ != "sandbox_profile_revisions"@
            &&& collection@ != "workspace_profile_revisions"@
            &&& collection@ != "agent_profile_revisions"@
        },
    }
}

pub open spec fn profile_parent_guard_rule(fields: [&str; 7]) -> bool {
    &&& fields@[0]@ == "_id"@
    &&& fields@[1]@ == "owner"@
    &&& fields@[2]@ == "draft_version"@
    &&& fields@[3]@ == "last_revision"@
    &&& fields@[4]@ == "trigger_publication_fence"@
    &&& fields@[5]@ == "account_erasure_fenced"@
    &&& fields@[6]@ == "account_erasure_fenced_at"@
}

pub open spec fn profile_revision_guard_rule(fields: [&str; 3]) -> bool {
    fields@[0]@ == "_id"@ && fields@[1]@ == "profile_id"@ && fields@[2]@ == "record"@
}

pub open spec fn profile_parent_rule(
    target: ProfileTarget<'_>, owner: Option<(&str, &str)>, fenced: Option<bool>, fenced_at: bool,
    retained_aggregate: Option<(&str, &str)>, retained_revision: Option<(&str, &str)>,
    draft: Option<i64>, result: ProfileParentAction,
) -> bool {
    let deleting = profile_retained_member(owner);
    let revision = target is Revision;
    let retained = if revision {
        profile_retained_member(retained_revision)
    } else {
        profile_retained_member(retained_aggregate)
    };
    let ready = deleting && fenced == Some(true) && fenced_at;
    let retire = ready && retained && !revision;
    let valid = draft.is_some() && draft->Some_0 < i64::MAX;
    match result {
        ProfileParentAction::Preserve => !deleting || (ready && revision && retained),
        ProfileParentAction::RequireDrain => deleting && !ready,
        ProfileParentAction::DeleteRevision => ready && revision && !retained,
        ProfileParentAction::DeleteAggregate => ready && !revision && !retained,
        ProfileParentAction::InvalidVersion => retire && !valid,
        ProfileParentAction::Retire { draft: next, disable_warmup } =>
            retire && valid && next as int == draft->Some_0 as int + 1 &&
            disable_warmup == (
                target matches ProfileTarget::Aggregate { collection, .. } && collection@ == "sandbox_profiles"@
            ),
    }
}

pub open spec fn profile_retained_member(pair: Option<(&str, &str)>) -> bool {
    pair matches Some((stored, member)) && stored@ == member@
}

pub open spec fn profile_changed_rule(count: u64, result: bool) -> bool {
    result <==> count == 1
}

}
