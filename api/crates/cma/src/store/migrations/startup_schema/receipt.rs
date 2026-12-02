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
    let attempt_id = completed
        .get_str("attempt")
        .map_err(|_| "startup schema attempt is invalid")?;
    let fence = completed
        .get_i64("fence")
        .map_err(|_| "startup schema fence is invalid")?;
    let identity = |record: &Document| {
        record.get_i32("schema").ok() == Some(1)
            && record.get_str("migration").ok() == Some(ID)
            && record.get_str("service").ok() == Some(atomic_lifecycle::SERVICE)
            && record.get_str("checksum").ok() == Some(manifest.checksum().as_str())
    };
    if !identity(&completed)
        || completed.get_str("kind").ok() != Some("completion")
        || attempt_id.is_empty()
        || fence <= 0
    {
        return Err("Agent Manager startup schema completion is invalid");
    }
    let attempt = read(attempt_id)
        .await
        .map_err(startup_io)?
        .ok_or("Agent Manager startup schema attempt is missing")?;
    if !identity(&attempt)
        || attempt.get_str("kind").ok() != Some("attempt")
        || attempt.get_str("outcome").ok() != Some("completed")
        || attempt.get_i64("fence").ok() != Some(fence)
    {
        return Err("Agent Manager startup schema attempt is invalid");
    }
    if !plan.inspect(db, replicas, creation_outcomes).await? {
        return Err("Agent Manager startup schema is incomplete");
    }
    Ok(())
}
