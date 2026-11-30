//! Check primary access to the same collection and read concern used by admission.
use super::RECORDS;
use mongodb::{
    bson::{doc, Document},
    options::{ReadConcern, SelectionCriteria},
    Database, ServerType,
};
use std::{sync::Arc, time::Duration};

pub(crate) async fn check_readiness(database: &Database) -> mongodb::error::Result<()> {
    // An indexed lookup exercises authorization and read concern without reading
    // any channel data or requiring a fixture document.
    database
        .collection::<Document>(RECORDS)
        .find_one(doc! {"_id": "gateway-readiness"})
        .projection(doc! {"_id": 1})
        // In direct-connection topology the driver can route a Primary read to
        // a secondary. Filter out read-only server types before issuing the query.
        .selection_criteria(SelectionCriteria::Predicate(Arc::new(|server| {
            matches!(
                server.server_type(),
                ServerType::RsPrimary
                    | ServerType::Standalone
                    | ServerType::Mongos
                    | ServerType::LoadBalancer
            )
        })))
        .read_concern(ReadConcern::majority())
        .max_time(Duration::from_millis(1500))
        .await
        .map(|_| ())
}
