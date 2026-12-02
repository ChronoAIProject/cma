use super::*;
use mongodb::options::ReadPreference;

pub(crate) async fn verify(db: &Database, replicas: bool, creation_outcomes: bool) -> Result<()> {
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
    if !plan.inspect(db, replicas, creation_outcomes).await? {
        return Err("Agent Manager startup schema is incomplete");
    }
    Ok(())
}
