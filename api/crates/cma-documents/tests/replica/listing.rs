use super::fixtures::{create, database, owner, recipient_directory, service, Blobs};
use super::test_hooks::TestHooks;
use cma_documents::{
    document_artifacts::{
        CreateDocument, DocumentError, DocumentPermission, DocumentQuery, DocumentStore,
        GrantDocument,
    },
    mongo_store::{MongoDocumentStore, COLLECTION},
};
use cma_types::{Authorization, Caller, Capability, SubjectId};
use mongodb::{
    bson::{doc, Document},
    options::{CollectionOptions, ReadConcern, WriteConcern},
};
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_listing_keeps_scope_literal_cursor_and_indexed_identity() {
    let database = database().await;
    let store = MongoDocumentStore::new(database.clone(), Arc::new(TestHooks));
    let rows = database.collection_with_options::<Document>(
        COLLECTION,
        CollectionOptions::builder()
            .read_concern(ReadConcern::majority())
            .write_concern(WriteConcern::majority())
            .build(),
    );
    let service = service(&store, Arc::new(Blobs::default()), false)
        .with_directory(recipient_directory("guest"));
    let guest = Caller::new(
        SubjectId::new("guest"),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let owned = service.create(&guest, "owned", create()).await.unwrap();
    let shared = service
        .create(
            &owner(),
            "shared",
            CreateDocument {
                title: "Example A.*".into(),
                ..create()
            },
        )
        .await
        .unwrap();
    service
        .grant(
            &owner(),
            &shared.id,
            "share",
            "guest",
            GrantDocument {
                expected_revision: 1,
                permission: DocumentPermission::Read,
            },
        )
        .await
        .unwrap();
    rows.update_one(
        doc! {"_id": &owned.id},
        doc! {"$set": {"recipient_subjects": ["guest"]}},
    )
    .await
    .unwrap();

    for (scope, expected) in [("owned", &owned.id), ("shared", &shared.id)] {
        let query = DocumentQuery {
            scope: Some(scope.into()),
            ..DocumentQuery::default()
        };
        let page = store.list("guest", &query).await.unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(&page[0].metadata.id, expected);
    }
    let mut ids = [owned.id, shared.id];
    ids.sort();
    let all = DocumentQuery {
        limit: Some(1),
        ..DocumentQuery::default()
    };
    let page = store.list("guest", &all).await.unwrap();
    assert_eq!(
        page.iter().map(|row| &row.metadata.id).collect::<Vec<_>>(),
        [&ids[0], &ids[1]]
    );

    let after = DocumentQuery {
        cursor: Some(ids[0].clone()),
        ..all
    };
    let page = store.list("guest", &after).await.unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].metadata.id, ids[1]);

    let literal = DocumentQuery {
        q: Some("A.*".into()),
        ..DocumentQuery::default()
    };
    let page = store.list("guest", &literal).await.unwrap();
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].metadata.title, "Example A.*");
    rows.update_one(
        doc! {"_id": &page[0].metadata.id},
        doc! {"$set": {"owner_subject": "foreign"}},
    )
    .await
    .unwrap();
    assert!(matches!(
        store.list("guest", &literal).await,
        Err(DocumentError::Corrupt)
    ));
    database.drop().await.unwrap();
}
