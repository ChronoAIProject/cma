//! MongoDB custody of the allocated usage producer destination.

use crate::{
    allocated_inventory::INVENTORY,
    allocated_producer_rules::{
        producer_bind_steps, producer_insert_outcome, producer_readback, ProducerBindStep,
        ProducerRecord,
    },
    allocated_project::{ProjectError, ProjectionTransaction},
    allocated_project_rules::projection_matched,
    completeness_contract::digest,
};
use mongodb::{bson::doc, error::Error as MongoError, ClientSession};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Producer {
    #[serde(rename = "_id")]
    id: Identity,
    document_schema_version: i64,
    destination: String,
    forbidden: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    usage_transport_namespace: String,
}

// formal: core — Run the proved insert and readback steps using the actual MongoDB observation and duplicate-key classification. | allocated_producer_rules::producer_bind_steps
pub async fn bind_producer<T: ProjectionTransaction>(
    io: &T,
    namespace: &str,
    destination: &str,
    duplicate_key: impl Fn(&MongoError) -> bool,
) -> Result<bool, ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};

    if !digest(destination) {
        return Err(Corrupt);
    }
    // An object key cannot collide with the string key used by the baseline inventory.
    let id = doc! {"usage_transport_namespace":namespace};
    let rows = io.collection(INVENTORY);
    let existing = rows.find_one(doc! {"_id":&id}).await.map_err(Driver)?;
    for step in producer_bind_steps(existing.is_some()) {
        match step {
            ProducerBindStep::Keep => {}
            ProducerBindStep::Insert => {
                let row = mongodb::bson::serialize_to_document(&Producer {
                    id: Identity {
                        usage_transport_namespace: namespace.into(),
                    },
                    document_schema_version: 1,
                    destination: destination.into(),
                    forbidden: false,
                })
                .map_err(|_| Corrupt)?;
                if let Err(error) = rows.insert_one(row).await {
                    let duplicate = duplicate_key(&error);
                    producer_insert_outcome(error, duplicate).map_err(Driver)?;
                }
            }
            ProducerBindStep::ReadBack => {
                let row = rows
                    .find_one(doc! {"_id":&id})
                    .await
                    .map_err(Driver)?
                    .ok_or(Corrupt)?;
                let producer: Producer =
                    mongodb::bson::deserialize_from_document(row).map_err(|_| Corrupt)?;
                return producer_readback(
                    ProducerRecord {
                        version: producer.document_schema_version,
                        destination: &producer.destination,
                        forbidden: producer.forbidden,
                    },
                    destination,
                )
                .ok_or(Corrupt);
            }
        }
    }
    Err(Corrupt)
}

// formal: core — Preserve the exact MongoDB type predicates and use its actual matched count. | allocated_project_rules::projection_matched
pub async fn forbid_producer<T: ProjectionTransaction>(
    io: &T,
    namespace: &str,
    destination: &str,
    session: &mut ClientSession,
) -> Result<(), ProjectError<T::FenceError>> {
    use ProjectError::{Corrupt, Driver};
    let identity = doc! {
        "_id":{"usage_transport_namespace":namespace},
        "document_schema_version":1_i64,
        "destination":destination,
        "$expr":{"$and":[
            {"$eq":[{"$type":"$_id"},"object"]},
            {"$eq":[{"$type":"$_id.usage_transport_namespace"},"string"]},
            {"$in":[{"$type":"$document_schema_version"},["int","long"]]},
            {"$eq":[{"$type":"$destination"},"string"]},
        ]},
    };
    let written = io
        .collection(INVENTORY)
        .update_one(identity, doc! {"$set":{"forbidden":true}})
        .session(session)
        .await
        .map_err(Driver)?;
    if !projection_matched(written.matched_count) {
        return Err(Corrupt);
    }
    Ok(())
}
