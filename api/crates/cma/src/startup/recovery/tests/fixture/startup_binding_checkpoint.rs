use cma_am_mongo_primitives::majority_collection;
use futures_util::TryStreamExt;
use layer2_core::agent_ownership::PROTOCOL_VERSION;
use mongodb::{
    bson::{doc, Bson, Document},
    Collection, Database,
};

const CURSOR: &str = "startup_binding_cursor";

pub(in crate::startup::recovery::tests) struct StartupBindingCheckpoint {
    members: Collection<Document>,
    member_id: String,
    placement_revision: i64,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Position {
    Beginning,
    After(String),
    Complete,
}

impl StartupBindingCheckpoint {
    pub(in crate::startup::recovery::tests) async fn assert_empty(database: &Database) {
        let members = majority_collection::<Document>(database, "cma_agent_manager_members");
        assert!(
            members.find_one(doc! {}).await.unwrap().is_none(),
            "a fresh fixture must not register before provider discovery"
        );
    }

    pub(in crate::startup::recovery::tests) async fn capture(
        database: &Database,
        relay_address: &str,
        placement_revision: u64,
    ) -> Self {
        let relay_address = url::Url::parse(relay_address).expect("serving relay origin");
        let placement_revision =
            i64::try_from(placement_revision).expect("BSON placement revision");
        let members = majority_collection::<Document>(database, "cma_agent_manager_members");
        let mut rows = members
            .find(active_member(
                doc! {"relay_address": relay_address.as_str()},
            ))
            .projection(doc! {CURSOR: 1})
            .limit(2)
            .await
            .expect("read serving membership");
        let row = rows
            .try_next()
            .await
            .expect("read serving membership")
            .expect("serving member registered");
        assert!(
            rows.try_next()
                .await
                .expect("check membership uniqueness")
                .is_none(),
            "expected exactly one serving member"
        );
        let member_id = row
            .get_str("_id")
            .expect("serving member identity")
            .to_owned();
        position(&row, placement_revision).expect("baseline placement revision");
        Self {
            members,
            member_id,
            placement_revision,
        }
    }

    pub(in crate::startup::recovery::tests) async fn has_advanced(&self) -> bool {
        let row = self
            .members
            .find_one(active_member(doc! {"_id": &self.member_id}))
            .projection(doc! {CURSOR: 1})
            .await
            .expect("read committed startup binding cursor");
        row.as_ref()
            .and_then(|row| position(row, self.placement_revision))
            // The fixture proved an empty collection before registration.
            // The first page may already have committed before HTTP polling.
            .is_some_and(|after| after > Position::Beginning)
    }
}

fn active_member(mut identity: Document) -> Document {
    identity.extend(doc! {
        "protocol": i64::from(PROTOCOL_VERSION),
        "draining": false,
        "$expr": {"$and": [
            {"$eq": [{"$type": "$expires_at"}, "date"]},
            {"$gt": ["$expires_at", "$$NOW"]},
        ]},
    });
    identity
}

fn position(row: &Document, placement_revision: i64) -> Option<Position> {
    let Some(cursor) = row.get(CURSOR) else {
        return Some(Position::Beginning);
    };
    let cursor = cursor
        .as_document()
        .expect("startup binding cursor document");
    let revision = cursor
        .get_i64("placement_revision")
        .expect("startup binding placement revision");
    if revision < placement_revision {
        return Some(Position::Beginning);
    }
    if revision > placement_revision {
        return None;
    }
    match cursor.get("after") {
        Some(Bson::String(after)) if !after.is_empty() => Some(Position::After(after.clone())),
        Some(Bson::Null) => Some(Position::Complete),
        _ => panic!("invalid startup binding cursor position"),
    }
}
