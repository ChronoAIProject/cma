use super::*;
use mongodb::options::ReadPreference;

pub(crate) async fn verify(
    db: &Database,
    config: &crate::config::Config,
    runtime_release: bool,
    cold_pool_retirement: bool,
) -> Result<()> {
    let plan = Plan::load(db).await?;
    let receipt = db.collection::<Document>(atomic_lifecycle::LEDGER);
    let manifest = plan.manifest()?;
    let read = |id: &str| {
        receipt
            .find_one(doc! {"_id":id})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .max_time(IO)
    };
    let completed = read(&format!("completed:{ID}"))
        .await
        .map_err(startup_io)?
        .ok_or("Agent Manager startup schema completion is missing")?;
    let (attempt_id, fence) =
        cma_service_migrations::completion_link(&completed, manifest, atomic_lifecycle::SERVICE)
            .ok_or("Agent Manager startup schema completion is invalid")?;
    let attempt = read(&attempt_id)
        .await
        .map_err(startup_io)?
        .ok_or("Agent Manager startup schema attempt is missing")?;
    if !cma_service_migrations::completed_attempt_matches(
        &attempt,
        manifest,
        atomic_lifecycle::SERVICE,
        &attempt_id,
        fence,
    ) {
        return Err("Agent Manager startup schema attempt is invalid");
    }
    let serving = serving_schema::load(db).await?;
    if !plan
        .inspect(
            db,
            config.agent_manager_replicas.is_some(),
            config.creation_outcomes.is_some(),
        )
        .await?
    {
        return Err("Agent Manager startup schema is incomplete");
    }
    let automatic = config.features.automatic_notifications;
    let notifications = cma_notifications::rules::notification_schema_requirement(
        config.features.notifications_enabled,
        Some(automatic),
    )
    .unwrap_or(automatic);
    if !serving_schema::inspect(
        db,
        &serving,
        serving_schema::Requirements {
            allocation_buckets: config.usage_metrics.views.allocation_rollups_enabled,
            shared_observation: config.features.agent_shared_observation,
            runtime_release,
            cold_pool_retirement,
            warm_pool_v2: config.runtime.warm_pool_v2_enabled(),
            account_deletion: config.account_deletion_enabled,
            notifications,
        },
    )
    .await?
    {
        return Err("Agent Manager startup schema is incomplete");
    }
    Ok(())
}
