//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(in super::super) enum Admission {
    Admitted,
    Bound { sandbox_id: String },
}

pub(in super::super) async fn bind(
    database: &Database,
    sandbox: &Sandbox,
    lease: &str,
    session: &mut ClientSession,
) -> Result<(), TransactionEventError> {
    let SandboxOrigin::Lifecycle { operation_id } = &sandbox.origin else {
        return Ok(());
    };
    let operations = database.collection::<Document>(COLLECTION);
    let mut claim = super::super::creation_outcomes::publication::live_claim(operation_id, lease);
    claim.insert("owner", sandbox.owner.as_str());
    let row = operations
        .find_one(claim.clone())
        .projection(doc! { "fresh_machine_origin": 1 })
        .session(&mut *session)
        .await
        .map_err(Driver)?
        .ok_or(Domain(SandboxStoreError::Conflict))?;
    let Some(marker) = row.get("fresh_machine_origin") else {
        return Ok(());
    };
    let marker: Admission = mongodb::bson::deserialize_from_bson(marker.clone())
        .map_err(|error| corrupt(error.to_string()))?;
    match marker {
        Admission::Bound { sandbox_id } if sandbox_id == sandbox.id.as_str() => return Ok(()),
        Admission::Bound { .. } => return Err(Domain(SandboxStoreError::Conflict)),
        Admission::Admitted => {}
    }
    claim.extend(doc! { "sandbox_id": Bson::Null, "fresh_machine_origin.state": "admitted" });
    let result = operations
        .update_one(
            claim,
            doc! {"$set": {"fresh_machine_origin": {
                "state": "bound", "sandbox_id": sandbox.id.as_str(),
            }}},
        )
        .session(session)
        .await
        .map_err(Driver)?;
    if result.matched_count == 1 {
        Ok(())
    } else {
        Err(Domain(SandboxStoreError::Conflict))
    }
}

pub(super) fn corrupt(reason: String) -> TransactionEventError {
    Domain(SandboxStoreError::Corrupt(reason))
}
