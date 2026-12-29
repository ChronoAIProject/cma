//! Project only reference pins and the authority needed to classify a survivor.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_sources_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_sources_rule(result@)))]
pub fn sources() -> Vec<(&'static str, Option<&'static str>, Vec<&'static str>)> {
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
