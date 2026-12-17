//! Activation is one-way until a separately reviewed all-writers-stopped migration.
use super::{
    store::{Store, Write},
    Error,
};
use crate::connections::store::index_id;
use mongodb::{
    bson::doc,
    options::{ReadPreference, SelectionCriteria},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::future::IntoFuture;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Floor {
    kind: String,
    protocol: u32,
    deployment: String,
}

pub(crate) async fn enforce(store: &Store, origin: &str, enabled: bool) -> Result<(), Error> {
    // A global record binds the deployment namespace too. Different public
    // origins must not accidentally split authority over the same database.
    let id = index_id("cmaeg-replica-protocol-floor-v1", &[]);
    let expected = Floor {
        kind: "cmaeg_replica_protocol_floor_v1".into(),
        protocol: 1,
        deployment: format!("{:x}", Sha256::digest(origin.as_bytes())),
    };
    if let Some((floor, _)) = store.read::<Floor>(&id, false).await? {
        return if enabled && floor == expected {
            Ok(())
        } else {
            Err(Error::Corrupt)
        };
    }
    if !enabled {
        return verify_no_members(store.collection(true)?).await;
    }
    match store
        .write(&id, &expected.deployment, &expected, Write::default())
        .await
    {
        Ok(_) => Ok(()),
        Err(Error::Busy) => match store.read::<Floor>(&id, false).await? {
            Some((floor, _)) if floor == expected => Ok(()),
            _ => Err(Error::Corrupt),
        },
        Err(error) => Err(error),
    }
}

async fn verify_no_members(
    records: mongodb::Collection<mongodb::bson::Document>,
) -> Result<(), Error> {
    // Membership must be absent across the database, even if the floor was
    // lost or the public origin changed. Retained draining members may still
    // finish work; only server-expired rows are safe to ignore.
    let member = tokio::time::timeout(
        super::config::STORE_TIMEOUT,
        records
            .find_one(doc! {
                "replica": {"$exists": true},
                "replica.kind": "member",
                "$expr": {"$or": [
                    {"$ne": [{"$type": "$expires_at"}, "date"]},
                    {"$gt": ["$expires_at", "$$NOW"]},
                ]},
            })
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .projection(doc! {"_id": 1})
            .into_future(),
    )
    .await
    .map_err(|_| Error::Unavailable)?
    .map_err(|_| Error::Unavailable)?;
    if member.is_some() {
        return Err(Error::Corrupt);
    }
    Ok(())
}

#[cfg(test)]
#[path = "protocol_tests.rs"]
mod tests;
