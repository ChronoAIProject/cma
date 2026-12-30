use cma_platform::profiles::mongo_store::{
    prepare_schema, MongoProfileCollections, ProfileSchemaPort,
};
use cma_types::StoreError;
use mongodb::{bson::Document, Client, Collection, Database, IndexModel};

#[derive(Default)]
struct StartupCalls {
    batches: Vec<Vec<String>>,
    refuse: Option<&'static str>,
}

#[async_trait::async_trait]
impl ProfileSchemaPort for StartupCalls {
    async fn ensure_collections(
        &mut self,
        _database: &Database,
        names: &[&str],
    ) -> Result<(), StoreError> {
        self.batches
            .push(names.iter().map(|name| (*name).to_owned()).collect());
        if self.refuse == Some("collections") {
            return Err(StoreError::Unavailable("fixture collection refusal".into()));
        }
        Ok(())
    }

    async fn startup_indexes(
        &mut self,
        collection: &Collection<Document>,
        indexes: Vec<IndexModel>,
    ) -> mongodb::error::Result<()> {
        let name = collection.name();
        let mut batch = vec![name.to_owned()];
        batch.extend(
            indexes
                .into_iter()
                .map(|index| index.options.unwrap().name.unwrap()),
        );
        self.batches.push(batch);
        if self.refuse == Some(name) {
            return Err(mongodb::error::Error::custom("fixture index refusal"));
        }
        Ok(())
    }
}

#[tokio::test]
async fn profile_mongo_startup_uses_ordered_collections_and_stops_on_refusal() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let database = client.database("profile_startup_fixture");
    let expected = [
        "agent_profiles",
        "agent_profile_revisions",
        "workspace_profiles",
        "workspace_profile_revisions",
        "sandbox_profiles",
        "sandbox_profile_revisions",
    ];
    let handles = MongoProfileCollections::handles(&database);
    assert_eq!(
        [
            handles.agent_profiles.name(),
            handles.agent_revisions.name(),
            handles.workspace_profiles.name(),
            handles.workspace_revisions.name(),
            handles.sandbox_profiles.name(),
            handles.sandbox_revisions.name(),
        ],
        expected
    );
    assert!(std::sync::Arc::ptr_eq(
        &handles.held_default_profiles,
        &handles.clone().held_default_profiles
    ));

    let mut recorded = StartupCalls::default();
    prepare_schema(&database, &mut recorded).await.unwrap();
    assert_eq!(recorded.batches[0], expected);
    assert_eq!(
        recorded.batches[1..]
            .iter()
            .map(|batch| batch[0].as_str())
            .collect::<Vec<_>>(),
        expected
    );
    assert_eq!(
        recorded.batches[2],
        [
            "agent_profile_revisions",
            "agent_profile_revisions_profile_revision"
        ]
    );

    let mut missing = StartupCalls {
        refuse: Some("collections"),
        ..StartupCalls::default()
    };
    assert!(matches!(prepare_schema(&database, &mut missing).await,
                     Err(StoreError::Unavailable(message)) if message == "fixture collection refusal"));
    assert_eq!(missing.batches, [expected.map(str::to_owned).to_vec()]);

    let mut refused = StartupCalls {
        refuse: Some("workspace_profiles"),
        ..StartupCalls::default()
    };
    assert!(matches!(prepare_schema(&database, &mut refused).await,
                     Err(StoreError::Unavailable(message)) if message.starts_with("profile indexes on workspace_profiles: ")));
    assert_eq!(&refused.batches, &recorded.batches[..4]);
}
