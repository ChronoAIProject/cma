//! Profile retirement and deletion authority for the retained graph.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_parent_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileParentAction {
    Preserve,
    RequireDrain,
    DeleteRevision,
    DeleteAggregate,
    InvalidVersion,
    Retire { draft: i64, disable_warmup: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileTarget<'a> {
    Revision {
        aggregate: &'static str,
        identity_field: &'static str,
    },
    Aggregate {
        collection: &'a str,
        identity_field: &'static str,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_target_rule(collection, result),
))]
pub fn profile_target(collection: &str) -> ProfileTarget<'_> {
    let aggregate = if collection == "sandbox_profile_revisions" {
        "sandbox_profiles"
    } else if collection == "workspace_profile_revisions" {
        "workspace_profiles"
    } else if collection == "agent_profile_revisions" {
        "agent_profiles"
    } else {
        return ProfileTarget::Aggregate {
            collection,
            identity_field: "_id",
        };
    };
    ProfileTarget::Revision {
        aggregate,
        identity_field: "profile_id",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_parent_guard_rule(result),
))]
pub fn profile_parent_guard() -> [&'static str; 7] {
    [
        "_id",
        "owner",
        "draft_version",
        "last_revision",
        "trigger_publication_fence",
        "account_erasure_fenced",
        "account_erasure_fenced_at",
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_revision_guard_rule(result)))]
pub fn profile_revision_guard() -> [&'static str; 3] {
    ["_id", "profile_id", "record"]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_parent_rule(target, owner, fenced, fenced_at, retained_aggregate, retained_revision, draft, result),
))]
pub fn profile_parent(
    target: ProfileTarget<'_>,
    owner: Option<(&str, &str)>,
    fenced: Option<bool>,
    fenced_at: bool,
    retained_aggregate: Option<(&str, &str)>,
    retained_revision: Option<(&str, &str)>,
    draft: Option<i64>,
) -> ProfileParentAction {
    let deleting = matches!(owner, Some((stored, subject)) if stored == subject);

    if !deleting {
        return ProfileParentAction::Preserve;
    }
    if fenced != Some(true) || !fenced_at {
        return ProfileParentAction::RequireDrain;
    }
    let collection = match target {
        ProfileTarget::Revision { .. } => {
            return if matches!(retained_revision, Some((stored, pin)) if stored == pin) {
                ProfileParentAction::Preserve
            } else {
                ProfileParentAction::DeleteRevision
            };
        }
        ProfileTarget::Aggregate { collection, .. } => collection,
    };
    if !matches!(retained_aggregate, Some((stored, pin)) if stored == pin) {
        return ProfileParentAction::DeleteAggregate;
    }
    match draft {
        Some(previous) if previous < i64::MAX => ProfileParentAction::Retire {
            draft: previous + 1,
            disable_warmup: collection == "sandbox_profiles",
        },
        _ => ProfileParentAction::InvalidVersion,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_changed_rule(count, result)))]
pub fn profile_changed(count: u64) -> bool {
    count == 1
}
