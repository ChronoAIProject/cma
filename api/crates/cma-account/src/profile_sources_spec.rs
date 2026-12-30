verus! {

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

}
