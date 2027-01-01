//! Read occupied child slots and retained legacy reservations in one session.

use std::collections::BTreeSet;

use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::shared_child_capacity_rules::{
    child_capacity_read, child_capacity_retained, ChildCapacityRead,
};

pub enum ChildCapacityError<Domain> {
    Domain(Domain),
    Driver(mongodb::error::Error),
    RetainedReservation,
}

// formal: core — Use the distinct IDs from the canonical row decoder to choose whether to read retained reservations. | shared_child_capacity_rules::child_capacity_read
pub async fn count_children<Id: Ord, Domain>(
    children: &Collection<Document>,
    active: Document,
    legacy: &Collection<Document>,
    reservation: Document,
    decode_id: fn(&Document) -> Result<Id, Domain>,
    session: &mut ClientSession,
) -> Result<u64, ChildCapacityError<Domain>> {
    let mut cursor = children
        .find(active)
        .limit(17)
        .session(&mut *session)
        .await
        .map_err(ChildCapacityError::Driver)?;
    let mut ids = BTreeSet::new();
    while cursor
        .advance(&mut *session)
        .await
        .map_err(ChildCapacityError::Driver)?
    {
        let row = cursor
            .deserialize_current()
            .map_err(ChildCapacityError::Driver)?;
        ids.insert(decode_id(&row).map_err(ChildCapacityError::Domain)?);
    }
    let count = ids.len() as u64;
    match child_capacity_read(count) {
        ChildCapacityRead::Count(count) => Ok(count),
        ChildCapacityRead::LegacyReservation => {
            count_with_legacy(legacy, reservation, count, session).await
        }
    }
}

// formal: core — Apply the actual legacy reservation query result to the decoded child count. | shared_child_capacity_rules::child_capacity_retained
async fn count_with_legacy<Domain>(
    collection: &Collection<Document>,
    filter: Document,
    count: u64,
    session: &mut ClientSession,
) -> Result<u64, ChildCapacityError<Domain>> {
    let retained = collection
        .find_one(filter)
        .projection(doc! {"_id": 1})
        .session(session)
        .await
        .map_err(ChildCapacityError::Driver)?;
    child_capacity_retained(count, retained.is_some())
        .map_err(|()| ChildCapacityError::RetainedReservation)
}
