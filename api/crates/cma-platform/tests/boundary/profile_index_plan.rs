use cma_platform::profiles::index_plan::profile_collection_indexes;

#[test]
fn startup_profile_indexes_cover_each_collection_in_order() {
    let batches = profile_collection_indexes();
    assert_eq!(
        batches.each_ref().map(|(name, _)| *name),
        [
            "agent_profiles",
            "agent_profile_revisions",
            "workspace_profiles",
            "workspace_profile_revisions",
            "sandbox_profiles",
            "sandbox_profile_revisions",
        ]
    );
    let names = batches.map(|(_, indexes)| {
        indexes
            .into_iter()
            .map(|index| {
                let options = index.options.unwrap();
                (options.name.unwrap(), options.unique)
            })
            .collect::<Vec<_>>()
    });
    let expected = [
        &[
            ("agent_profiles_owner_updated", None),
            ("agent_profiles_marketplace", None),
            ("agent_profiles_marketplace_order", None),
            ("agent_profiles_marketplace_text", None),
        ][..],
        &[("agent_profile_revisions_profile_revision", Some(true))],
        &[
            ("workspace_profiles_owner_updated", None),
            ("workspace_profiles_marketplace", None),
            ("workspace_profiles_marketplace_order", None),
            ("workspace_profiles_marketplace_text", None),
        ],
        &[("workspace_profile_revisions_profile_revision", Some(true))],
        &[
            ("sandbox_profiles_owner_updated", None),
            ("sandbox_profiles_marketplace", None),
            ("sandbox_profiles_marketplace_order", None),
            ("sandbox_profiles_marketplace_text", None),
        ],
        &[("sandbox_profile_revisions_profile_revision", Some(true))],
    ];
    for (actual, expected) in names.iter().zip(expected) {
        let names: Vec<_> = actual
            .iter()
            .map(|(name, unique)| (name.as_str(), *unique))
            .collect();
        assert_eq!(names, expected);
    }
}
