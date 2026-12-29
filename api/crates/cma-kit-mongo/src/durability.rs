//! Mongo collection defaults required by authority-bearing records.

use mongodb::options::{CollectionOptions, ReadConcern, WriteConcern};
use mongodb::{Collection, Database};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("durability_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MajorityCollectionOptions<'a> {
    pub name: &'a str,
    pub majority_read: bool,
    pub majority_write: bool,
}

/// Projection — Use the exact supplied name and explicitly require majority reads and writes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures majority_collection_options_rule(name, result)))]
pub fn majority_collection_options(name: &str) -> MajorityCollectionOptions<'_> {
    MajorityCollectionOptions {
        name,
        majority_read: true,
        majority_write: true,
    }
}

/// Open a collection whose reads and writes use a replica-set majority.
///
/// Setting both concerns on the collection prevents authority decisions from
/// observing rollbackable local state and makes every write wait for durable
/// acknowledgement. Multi-record decisions still use a snapshot transaction.
// formal: core — Pass the requested name to a collection with majority read and write concerns. | driver boundary | Apply the selected concerns to the original database and leave selection criteria to the driver defaults. | durability::majority_collection_options
pub fn majority_collection<T: Send + Sync>(database: &Database, name: &str) -> Collection<T> {
    let options = majority_collection_options(name);
    database.collection_with_options(
        options.name,
        CollectionOptions::builder()
            .read_concern(options.majority_read.then(ReadConcern::majority))
            .write_concern(options.majority_write.then(WriteConcern::majority))
            .build(),
    )
}

#[cfg(test)]
mod tests {
    use mongodb::options::{Acknowledgment, ReadConcernLevel};

    use super::*;

    #[tokio::test]
    async fn authority_collections_require_majority_reads_and_writes() {
        let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
            .await
            .expect("URI parses without opening a connection");
        let collection =
            majority_collection::<mongodb::bson::Document>(&client.database("test"), "authority");
        assert_eq!(
            collection.read_concern().map(|concern| &concern.level),
            Some(&ReadConcernLevel::Majority)
        );
        assert_eq!(
            collection
                .write_concern()
                .and_then(|concern| concern.w.as_ref()),
            Some(&Acknowledgment::Majority)
        );
    }
}
