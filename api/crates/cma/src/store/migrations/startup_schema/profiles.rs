use super::*;

pub(super) async fn uses_seeded_profiles(db: &Database) -> Result<bool> {
    let Some(stored) = MongoPlatformSettingsStore::handles(db, InitialSettings::new(false))
        .read_for_startup()
        .await
        .map_err(|_| "invalid default profile settings")?
    else {
        return Ok(false);
    };
    let defaults = stored.settings.defaults;
    Ok(
        defaults.agent_profile.id.as_str() == layer2_core::DEFAULT_AGENT_PROFILE_ID
            || defaults.workspace_profile.id.as_str() == layer2_core::DEFAULT_WORKSPACE_PROFILE_ID
            || defaults.sandbox_profile.id.as_str() == layer2_core::DEFAULT_SANDBOX_PROFILE_ID,
    )
}

pub(super) fn profile_spec(profiles: &DefaultProfileConfig) -> DefaultProfileSpec {
    DefaultProfileSpec {
        cpu_millis: profiles.cpu_millis,
        memory_mib: profiles.memory_mib,
        agent_model: profiles.agent_model.clone(),
        agent_effort: profiles.agent_effort,
    }
}

pub(super) async fn profiles_present(db: &Database) -> Result<bool> {
    if !uses_seeded_profiles(db).await? {
        return Ok(true);
    }
    for &(collection, profile) in PROFILE_SEEDS {
        let key = if collection.ends_with("_revisions") {
            crate::store::profile_documents::revision_key(
                profile,
                layer2_core::DEFAULT_PROFILE_REVISION,
            )
        } else {
            profile.to_owned()
        };
        let row = db
            .collection::<Document>(collection)
            .find_one(doc! {"_id":key})
            .projection(doc! {"_id":1})
            .read_concern(ReadConcern::majority())
            .max_time(IO)
            .await
            .map_err(startup_io)?;
        if row.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn store(database: &Database, containment: bool) -> MongoProfileStore {
    let mut store = MongoProfileStore::handles(database);
    store.startup_document_containment = containment;
    store
}
