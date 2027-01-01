verus! {

pub open spec fn profile_page_rule(source: usize, empty: bool, external_sources: usize, result: ProfilePage) -> bool {
    if source as int > 9 + external_sources as int {
        result is Invalid
    } else if source as int == 9 + external_sources as int || (source >= 3 && empty) {
        result is Finish
    } else {
        match source {
            0 => result matches ProfilePage::Owner(name, kind) && name@ == "sandbox_profiles"@ && kind == 0,
            1 => result matches ProfilePage::Owner(name, kind) && name@ == "workspace_profiles"@ && kind == 1,
            2 => result matches ProfilePage::Owner(name, kind) && name@ == "agent_profiles"@ && kind == 2,
            3 => result matches ProfilePage::Draft(name) && name@ == "sandbox_profiles"@,
            4 => result matches ProfilePage::Draft(name) && name@ == "workspace_profiles"@,
            5 => result matches ProfilePage::Draft(name) && name@ == "agent_profiles"@,
            6 => result matches ProfilePage::Revision(name) && name@ == "sandbox_profile_revisions"@,
            7 => result matches ProfilePage::Revision(name) && name@ == "workspace_profile_revisions"@,
            8 => result matches ProfilePage::Revision(name) && name@ == "agent_profile_revisions"@,
            _ => result matches ProfilePage::External(index) && index as int + 9 == source as int,
        }
    }
}

pub open spec fn profile_page_cursor_rule<T>(
    source: usize, owner: usize, subjects: usize, rows: usize, external_sources: usize,
    last: Option<T>, result: ProfilePageCursor<T>,
) -> bool {
    let invalid = source as int >= 9 + external_sources as int || (source < 3 && owner >= subjects);
    if invalid {
        result is Invalid
    } else if rows >= 500 {
        result == ProfilePageCursor::Continue(last)
    } else if source < 3 && owner as int + 1 < subjects as int {
        result == ProfilePageCursor::Advance { source, owner_index: (owner as int + 1) as usize }
    } else if source == usize::MAX {
        result is Invalid
    } else {
        result == ProfilePageCursor::Advance { source: (source as int + 1) as usize, owner_index: 0 }
    }
}

pub open spec fn profile_charge_rule(used: usize, budget: ProfileBudget, result: ProfileCharge) -> bool {
    let (class, limit, children) = match budget {
        ProfileBudget::Owned => ("owned Profiles", 20_000int, 0int),
        ProfileBudget::Links(children) => ("Profile revision links", 100_000int, children as int),
    };
    let requested = used as int + children + 1;
    match result {
        ProfileCharge::Continue(total) => requested <= limit && total as int == requested,
        ProfileCharge::Exhausted { class: observed, limit: observed_limit, recorded } =>
            requested > limit && observed@ == class@ && observed_limit as int == limit &&
            recorded as int == if requested > usize::MAX { usize::MAX as int } else { requested },
    }
}

pub open spec fn profile_field(field: Option<&str>) -> Option<Seq<char>> {
    match field {
        Some(value) => Some(value@),
        None => None,
    }
}

pub open spec fn profile_projection_rule(page: ProfilePage, result: ProfileProjection) -> bool {
    let fields = result.fields@;
    let owner = profile_field(result.owner_field);
    &&& result.id_field@ == "_id"@
    &&& result.limit == 500
    &&& match page {
        ProfilePage::Owner(..) => {
            &&& owner == Some("owner"@)
            &&& profile_field(fields[0]) == Some("owner"@)
            &&& fields[1].is_none() && fields[2].is_none() && fields[3].is_none()
            &&& fields[4].is_none() && fields[5].is_none() && fields[6].is_none()
        },
        ProfilePage::Draft(_) => {
            &&& owner == Some("owner"@)
            &&& profile_field(fields[0]) == Some("owner"@)
            &&& profile_field(fields[1]) == Some("record.draft.workspace_profiles"@)
            &&& profile_field(fields[2]) == Some("record.draft.agent_profiles"@)
            &&& profile_field(fields[3]) == Some("record.forked_from"@)
            &&& fields[4].is_none() && fields[5].is_none() && fields[6].is_none()
        },
        ProfilePage::Revision(_) => {
            &&& owner.is_none()
            &&& profile_field(fields[0]) == Some("document_schema_version"@)
            &&& profile_field(fields[1]) == Some("profile_id"@)
            &&& profile_field(fields[2]) == Some("revision"@)
            &&& profile_field(fields[3]) == Some("record.profile_id"@)
            &&& profile_field(fields[4]) == Some("record.revision"@)
            &&& profile_field(fields[5]) == Some("record.content.workspace_profiles"@)
            &&& profile_field(fields[6]) == Some("record.content.agent_profiles"@)
        },
        _ => {
            &&& owner.is_none()
            &&& fields[0].is_none() && fields[1].is_none() && fields[2].is_none() && fields[3].is_none()
            &&& fields[4].is_none() && fields[5].is_none() && fields[6].is_none()
        },
    }
}

pub open spec fn profile_sandbox_scope_rule(collection: &str, result: Option<&str>) -> bool {
    let sandbox = collection@ == "sandboxes"@ || collection@ == "workspaces"@ || collection@ == "agents"@;
    result.is_some() == sandbox && (result.is_some() ==> result->Some_0@ == "sandbox_id"@)
}


pub open spec fn profile_match_member(observation: Option<(&str, &str)>) -> bool {
    observation matches Some((observed, member)) && observed@ == member@
}

pub open spec fn profile_external_roots_rule(
    owner: Option<(&str, &str)>, id: Option<(&str, &str)>, sandbox: Option<(&str, &str)>, keep: bool,
) -> bool {
    keep == (!profile_match_member(owner) || profile_match_member(id) || profile_match_member(sandbox))
}

pub open spec fn worker_paths() -> Seq<&'static str> {
    seq![
        "record.source.sandbox_profile", "record.source.workspace_profile", "record.source.agent_profile",
        "record.profiles.sandbox", "record.profiles.workspace", "record.profiles.agent"
    ]
}

pub open spec fn expected_profile_sources() -> Seq<(&'static str, Option<&'static str>, Seq<&'static str>)> {
    let owner = Some("owner");
    let profile = seq!["record.profile"];
    seq![
        ("sandboxes", owner, profile),
        ("workspaces", owner, profile),
        ("agents", owner, profile),
        ("bots", owner, seq!["bot.profiles.sandbox", "bot.profiles.workspace", "bot.profiles.agent"]),
        ("trigger_definitions", owner, seq!["record.draft.target", "record.revisions.content.target"]),
        ("trigger_definition_revisions", owner, seq!["record.content.target"]),
        ("event_worker_profiles", owner, worker_paths()),
        ("event_worker_profile_revisions", owner, worker_paths()),
        ("platform_settings", None::<&str>, seq!["settings.defaults"]),
    ]
}

pub open spec fn profile_source_matches(
    actual: (&'static str, Option<&'static str>, Vec<&'static str>),
    expected: (&'static str, Option<&'static str>, Seq<&'static str>),
) -> bool {
    actual.0 == expected.0 && actual.1 == expected.1 && actual.2@ =~= expected.2
}

pub open spec fn profile_sources_rule(result: Seq<(&'static str, Option<&'static str>, Vec<&'static str>)>) -> bool {
    let expected = expected_profile_sources();
    &&& result.len() == 9
    &&& profile_source_matches(result[0], expected[0])
    &&& profile_source_matches(result[1], expected[1])
    &&& profile_source_matches(result[2], expected[2])
    &&& profile_source_matches(result[3], expected[3])
    &&& profile_source_matches(result[4], expected[4])
    &&& profile_source_matches(result[5], expected[5])
    &&& profile_source_matches(result[6], expected[6])
    &&& profile_source_matches(result[7], expected[7])
    &&& profile_source_matches(result[8], expected[8])
}

pub open spec fn profile_page_growth(size: ProfilePageSize<'_>) -> int {
    if size.after > size.before { size.after as int - size.before as int } else { 0 }
}

pub open spec fn profile_maximum_growth(sizes: Seq<ProfilePageSize<'_>>, selected: int) -> bool {
    &&& 0 <= selected < sizes.len()
    &&& 0 < profile_page_growth(sizes[selected])
    &&& forall |i: int| 0 <= i < sizes.len() ==>
        #[trigger] profile_page_growth(sizes[i]) <= profile_page_growth(sizes[selected])
}

pub open spec fn profile_capacity_subject_rule(
    sizes: Seq<ProfilePageSize<'_>>, result: Option<&str>,
) -> bool {
    match result {
        None => forall |i: int| 0 <= i < sizes.len() ==> #[trigger] profile_page_growth(sizes[i]) == 0,
        Some(subject) => exists |i: int| #[trigger] profile_maximum_growth(sizes, i)
            && sizes[i].subject@ == subject@
            && (forall |j: int| i < j < sizes.len() ==>
                #[trigger] profile_page_growth(sizes[j]) < profile_page_growth(sizes[i])),
    }
}

}
