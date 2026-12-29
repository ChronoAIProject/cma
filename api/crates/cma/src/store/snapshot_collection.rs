//! Explicit read concern for snapshot sessions, preserving collection policy.

use mongodb::{
    bson::Document,
    options::{CollectionOptions, ReadConcern},
    Collection,
};

pub(super) fn collection(source: &Collection<Document>, snapshot: bool) -> Collection<Document> {
    if snapshot {
        source
            .client()
            .database(&source.namespace().db)
            .collection_with_options(
                source.name(),
                CollectionOptions::builder()
                    .read_concern(ReadConcern::snapshot())
                    .write_concern(source.write_concern().cloned())
                    .selection_criteria(source.selection_criteria().cloned())
                    .build(),
            )
    } else {
        source.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::collection as snapshot_collection;
    use cma_am_mongo_primitives::majority_collection;
    use mongodb::{
        bson,
        options::{
            Acknowledgment, ClientOptions, CollectionOptions, DatabaseOptions, ReadConcern,
            ReadConcernLevel, ReadPreference, SelectionCriteria, WriteConcern,
        },
        Client,
    };
    use std::time::Duration;

    #[tokio::test]
    async fn collection_concerns_preserve_existing_options() {
        let options = ClientOptions::builder()
            .default_database("snapshot_client_fixture".to_owned())
            .selection_criteria(SelectionCriteria::ReadPreference(ReadPreference::Primary))
            .write_concern(WriteConcern::builder().w(Acknowledgment::Nodes(1)).build())
            .build();
        let client = Client::with_options(options).unwrap();
        let database = client.database("fixture");
        let write = WriteConcern::builder()
            .w(Acknowledgment::Nodes(2))
            .journal(true)
            .w_timeout(Duration::from_secs(17))
            .build();
        let explicit = SelectionCriteria::ReadPreference(ReadPreference::Secondary {
            options: Default::default(),
        });
        let inherited_selection =
            SelectionCriteria::ReadPreference(ReadPreference::SecondaryPreferred {
                options: Default::default(),
            });
        let source = database.collection_with_options::<bson::Document>(
            " Source ",
            CollectionOptions::builder()
                .read_concern(ReadConcern::local())
                .write_concern(write.clone())
                .selection_criteria(explicit.clone())
                .build(),
        );
        let database_with_defaults = client.database_with_options(
            "fixture",
            DatabaseOptions::builder()
                .read_concern(ReadConcern::local())
                .write_concern(write.clone())
                .selection_criteria(inherited_selection.clone())
                .build(),
        );
        let inherited = database_with_defaults.collection::<bson::Document>(" Inherited ");
        let authority = majority_collection(&database_with_defaults, " Authority ");
        for (source, name, original_read, original_write, selection) in [
            (
                source,
                " Source ",
                ReadConcernLevel::Local,
                write.clone(),
                &explicit,
            ),
            (
                inherited,
                " Inherited ",
                ReadConcernLevel::Local,
                write,
                &inherited_selection,
            ),
            (
                authority,
                " Authority ",
                ReadConcernLevel::Majority,
                WriteConcern::majority(),
                &inherited_selection,
            ),
        ] {
            for (snapshot, expected) in
                [(false, &original_read), (true, &ReadConcernLevel::Snapshot)]
            {
                let result = snapshot_collection(&source, snapshot);
                assert_eq!(result.namespace().db, "fixture");
                assert_eq!(result.name(), name);
                assert_eq!(result.read_concern().map(|c| &c.level), Some(expected));
                let client_default = result.client().default_database();
                assert_eq!(
                    client_default.as_ref().map(mongodb::Database::name),
                    Some("snapshot_client_fixture")
                );
                assert_eq!(result.write_concern(), Some(&original_write));
                assert_eq!(result.selection_criteria(), Some(selection));
            }
            assert_eq!(
                source.read_concern().map(|c| &c.level),
                Some(&original_read)
            );
            assert_eq!(source.write_concern(), Some(&original_write));
            assert_eq!(source.selection_criteria(), Some(selection));
        }

        let default_client = Client::with_options(ClientOptions::default()).unwrap();
        let default_source = default_client
            .database("fixture")
            .collection::<bson::Document>("Unconfigured");
        for (snapshot, expected) in [(false, None), (true, Some(ReadConcernLevel::Snapshot))] {
            let result = snapshot_collection(&default_source, snapshot);
            assert_eq!(result.namespace(), default_source.namespace());
            assert_eq!(result.read_concern().map(|c| &c.level), expected.as_ref());
            assert_eq!(result.write_concern(), None);
            assert_eq!(result.selection_criteria(), None);
        }
    }
}
