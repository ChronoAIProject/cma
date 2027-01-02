//! Profile discovery and survivor decisions for one durable cohort.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_discovery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PROFILE_PAGE_SIZE: usize = 500;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfilePage {
    Invalid,
    Finish,
    Owner(&'static str, u8),
    Draft(&'static str),
    Revision(&'static str),
    External(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_page_rule(source, empty, external_sources, result)))]
pub fn profile_page(source: usize, empty: bool, external_sources: usize) -> ProfilePage {
    if source >= 9 && source - 9 > external_sources {
        return ProfilePage::Invalid;
    }
    if (source >= 9 && source - 9 == external_sources) || (source >= 3 && empty) {
        return ProfilePage::Finish;
    }
    match source {
        0 => ProfilePage::Owner("sandbox_profiles", 0),
        1 => ProfilePage::Owner("workspace_profiles", 1),
        2 => ProfilePage::Owner("agent_profiles", 2),
        3 => ProfilePage::Draft("sandbox_profiles"),
        4 => ProfilePage::Draft("workspace_profiles"),
        5 => ProfilePage::Draft("agent_profiles"),
        6 => ProfilePage::Revision("sandbox_profile_revisions"),
        7 => ProfilePage::Revision("workspace_profile_revisions"),
        8 => ProfilePage::Revision("agent_profile_revisions"),
        _ => ProfilePage::External(source - 9),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ProfilePageCursor<T> {
    Continue(Option<T>),
    Advance { source: usize, owner_index: usize },
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_page_cursor_rule(source, owner_index, subjects, rows, external_sources, last, result),
))]
pub fn profile_page_cursor<T>(
    source: usize,
    owner_index: usize,
    subjects: usize,
    rows: usize,
    external_sources: usize,
    last: Option<T>,
) -> ProfilePageCursor<T> {
    if (source >= 9 && source - 9 >= external_sources)
        || (source < 3 && owner_index >= subjects)
    {
        return ProfilePageCursor::Invalid;
    }
    if rows >= PROFILE_PAGE_SIZE {
        return ProfilePageCursor::Continue(last);
    }
    if source < 3 && owner_index < subjects - 1 {
        ProfilePageCursor::Advance {
            source,
            owner_index: owner_index + 1,
        }
    } else {
        match source.checked_add(1) {
            Some(source) => ProfilePageCursor::Advance { source, owner_index: 0 },
            None => ProfilePageCursor::Invalid,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileBudget {
    Owned,
    Links(usize),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileCharge {
    Continue(usize),
    Exhausted {
        class: &'static str,
        limit: usize,
        recorded: usize,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_charge_rule(used, budget, result)))]
pub fn profile_charge(used: usize, budget: ProfileBudget) -> ProfileCharge {
    let (class, limit, children) = match budget {
        ProfileBudget::Owned => ("owned Profiles", 20_000usize, 0),
        ProfileBudget::Links(children) => ("Profile revision links", 100_000usize, children),
    };
    let charged = match used.checked_add(children) {
        Some(total) => total,
        None => usize::MAX,
    };
    let recorded = match charged.checked_add(1) {
        Some(total) => total,
        None => usize::MAX,
    };
    if recorded > limit {
        ProfileCharge::Exhausted {
            class,
            limit,
            recorded,
        }
    } else {
        ProfileCharge::Continue(recorded)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileProjection {
    pub id_field: &'static str,
    pub limit: usize,
    pub owner_field: Option<&'static str>,
    pub fields: [Option<&'static str>; 7],
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_projection_rule(page, result)))]
pub fn profile_projection(page: ProfilePage) -> ProfileProjection {
    match page {
        ProfilePage::Owner(_, _) => ProfileProjection {
            id_field: "_id",
            limit: PROFILE_PAGE_SIZE,
            owner_field: Some("owner"),
            fields: [Some("owner"), None, None, None, None, None, None],
        },
        ProfilePage::Draft(_) => ProfileProjection {
            id_field: "_id",
            limit: PROFILE_PAGE_SIZE,
            owner_field: Some("owner"),
            fields: [
                Some("owner"),
                Some("record.draft.workspace_profiles"),
                Some("record.draft.agent_profiles"),
                Some("record.forked_from"),
                None,
                None,
                None,
            ],
        },
        ProfilePage::Revision(_) => ProfileProjection {
            id_field: "_id",
            limit: PROFILE_PAGE_SIZE,
            owner_field: None,
            fields: [
                Some("document_schema_version"),
                Some("profile_id"),
                Some("revision"),
                Some("record.profile_id"),
                Some("record.revision"),
                Some("record.content.workspace_profiles"),
                Some("record.content.agent_profiles"),
            ],
        },
        _ => ProfileProjection {
            id_field: "_id",
            limit: PROFILE_PAGE_SIZE,
            owner_field: None,
            fields: [None, None, None, None, None, None, None],
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_sandbox_scope_rule(collection, result)))]
pub fn profile_sandbox_scope(collection: &str) -> Option<&'static str> {
    if collection == "sandboxes" || collection == "workspaces" || collection == "agents" {
        Some("sandbox_id")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(keep =>
    ensures profile_external_roots_rule(owner, id, sandbox, keep),
))]
pub fn profile_external_roots(
    owner: Option<(&str, &str)>,
    id: Option<(&str, &str)>,
    sandbox: Option<(&str, &str)>,
) -> bool {
    !matches!(owner, Some((stored, member)) if stored == member)
        || matches!(id, Some((stored, organization)) if stored == organization)
        || matches!(sandbox, Some((stored, organization)) if stored == organization)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_sources_rule(result@)))]
pub fn profile_sources() -> Vec<(&'static str, Option<&'static str>, Vec<&'static str>)> {
    let worker_paths = [
        "record.source.sandbox_profile",
        "record.source.workspace_profile",
        "record.source.agent_profile",
        "record.profiles.sandbox",
        "record.profiles.workspace",
        "record.profiles.agent",
    ];
    let mut worker = Vec::with_capacity(worker_paths.len());
    let mut worker_revisions = Vec::with_capacity(worker_paths.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= worker_paths.len(),
            worker@ =~= worker_paths@.take(index as int),
            worker_revisions@ =~= worker_paths@.take(index as int),
        decreases worker_paths.len() - index
    ))]
    while index < worker_paths.len() {
        worker.push(worker_paths[index]);
        worker_revisions.push(worker_paths[index]);
        index += 1;
    }
    vec![
        ("sandboxes", Some("owner"), vec!["record.profile"]),
        ("workspaces", Some("owner"), vec!["record.profile"]),
        ("agents", Some("owner"), vec!["record.profile"]),
        (
            "bots",
            Some("owner"),
            vec![
                "bot.profiles.sandbox",
                "bot.profiles.workspace",
                "bot.profiles.agent",
            ],
        ),
        (
            "trigger_definitions",
            Some("owner"),
            vec!["record.draft.target", "record.revisions.content.target"],
        ),
        (
            "trigger_definition_revisions",
            Some("owner"),
            vec!["record.content.target"],
        ),
        ("event_worker_profiles", Some("owner"), worker),
        (
            "event_worker_profile_revisions",
            Some("owner"),
            worker_revisions,
        ),
        ("platform_settings", None, vec!["settings.defaults"]),
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProfilePageSize<'a> {
    pub subject: &'a str,
    pub before: usize,
    pub after: usize,
}

/// Attribute growth to the last subject with the greatest positive increase.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_capacity_subject_rule(sizes@, result),
))]
pub fn profile_capacity_subject<'a>(sizes: &[ProfilePageSize<'a>]) -> Option<&'a str> {
    let mut largest = 0;
    let mut selected: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= sizes.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] profile_page_growth(sizes@[i]) <= largest,
            selected.is_none() ==> largest == 0,
            selected.is_some() ==> {
                let chosen = selected->Some_0 as int;
                &&& 0 <= chosen < index
                &&& 0 < largest
                &&& profile_page_growth(sizes@[chosen]) == largest
                &&& forall |i: int| chosen < i < index ==> #[trigger] profile_page_growth(sizes@[i]) < largest
            },
        decreases sizes.len() - index,
    ))]
    while index < sizes.len() {
        let size = &sizes[index];
        let growth = size.after.saturating_sub(size.before);
        if growth != 0 && growth >= largest {
            selected = Some(index);
            largest = growth;
        }
        index += 1;
    }
    match selected {
        Some(chosen) => {
            let subject = sizes[chosen].subject;
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(profile_maximum_growth(sizes@, chosen as int));
                assert(profile_capacity_subject_rule(sizes@, Some(subject))) by {
                    assert(exists |i: int| #[trigger] profile_maximum_growth(sizes@, i)
                        && sizes@[i].subject@ == subject@
                        && (forall |j: int| i < j < sizes@.len() ==>
                            #[trigger] profile_page_growth(sizes@[j]) < profile_page_growth(sizes@[i]))) by {
                        assert(sizes@[chosen as int].subject@ == subject@);
                    }
                }
            }
            Some(subject)
        }
        None => {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert forall |i: int| 0 <= i < sizes@.len() implies
                    #[trigger] profile_page_growth(sizes@[i]) == 0 by {
                    assert(profile_page_growth(sizes@[i]) >= 0);
                }
            }
            None
        }
    }
}
