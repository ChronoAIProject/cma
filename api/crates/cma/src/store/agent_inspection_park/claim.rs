//! Bind an admitted retry to the new work fence in the claim transaction.
use super::*;
use layer2_core::sandbox::{lifecycle::MajorOpKind, Sandbox};

pub(in crate::store) enum ClaimPark {
    Proceed,
    Hold,
    Retry(Document),
}

pub(in crate::store) async fn for_claim(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    parent: &Sandbox,
    successor: &ActiveOpLease,
    session: &mut ClientSession,
) -> Result<ClaimPark, SandboxStoreError> {
    if !store.agent_inspection_parking {
        return Ok(ClaimPark::Proceed);
    }
    let Ok(marker) = row.get_document(FIELD) else {
        return Ok(ClaimPark::Proceed);
    };
    if !row.contains_key("op_lease") || marker.get_str("operation").is_err() {
        return Ok(ClaimPark::Proceed);
    }
    let incumbent = row_lease(row)?;
    if marker.get_i64("version").ok() != Some(1)
        || marker.get_bool("inspection_confirmed").unwrap_or(false)
        || marker.get_str("id").is_err()
        || marker.get_str("operation").ok() != Some(incumbent.op_id.as_str())
        || marker
            .get_i64("fence")
            .ok()
            .and_then(|value| u64::try_from(value).ok())
            != Some(incumbent.op_fence)
        || marker
            .get_i64("originating_fence")
            .ok()
            .and_then(|value| u64::try_from(value).ok())
            != Some(incumbent.originating_fence())
        || successor.op_id != incumbent.op_id
        || successor.op_kind != incumbent.op_kind
        || successor.originating_fence() != incumbent.originating_fence()
        || successor.deadline_at_ms != incumbent.deadline_at_ms
        || successor.op_fence < incumbent.op_fence
        || marker
            .get_document("binding")
            .ok()
            .and_then(|binding| {
                mongodb::bson::deserialize_from_document::<RuntimeBinding>(binding.clone()).ok()
            })
            .as_ref()
            != parent.runtime.as_ref()
    {
        return Ok(ClaimPark::Proceed);
    }
    if successor.op_fence == incumbent.op_fence {
        return Ok(
            if matches!(
                incumbent.op_kind,
                MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
            ) {
                ClaimPark::Hold
            } else {
                ClaimPark::Proceed
            },
        );
    }
    if !marker.get_bool("retry").unwrap_or(false) {
        let Ok(probe_at) = marker.get_datetime("probe_at") else {
            return Ok(ClaimPark::Hold);
        };
        let Some((_, now)) =
            super::super::agent_failure_pacing::ownership::server_row(store, &current.id, session)
                .await?
        else {
            return Ok(ClaimPark::Hold);
        };
        if *probe_at > now {
            return Ok(ClaimPark::Hold);
        }
    }
    let mut consumed = marker.clone();
    consumed.remove("probe_at");
    consumed.remove("retry");
    consumed.insert("probe_spent", true);
    consumed.insert("retry_claimed", true);
    let generation = next_observation_generation(Some(marker))?;
    consumed.insert("id", observation_id(&current.id, successor, generation)?);
    consumed.insert("generation", generation);
    consumed.insert(
        "fence",
        signed(successor.op_fence, "inspection retry operation fence")
            .map_err(SandboxStoreError::Corrupt)?,
    );
    Ok(ClaimPark::Retry(consumed))
}
