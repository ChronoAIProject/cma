use super::super::binding_collections as bootstrap;
use super::*;
use crate::store::{
    bindings::{binding_fixture, indexes_v1::COLLECTIONS, BindingCollections},
    sandbox_mongo::MongoSandboxStore,
    schema::StartupObserver,
};
use layer2_core::sandbox::binding::BindingStore;
use mongodb::Database;

const ID: &str = "am-binding-collections-v1";
const PARTIAL: &str = "binding collection bootstrap refused: partial binding schema";

async fn apply_bootstrap(db: &Database) -> Result<Value> {
    let step = Step::parse(ID)?;
    let ledger = ledger::Ledger::for_step(db.client().clone(), db.clone(), step);
    bootstrap::apply(&ledger, db, &identity()).await
}

async fn serving_store(db: &Database) -> MongoSandboxStore {
    let mut store = MongoSandboxStore::audit_handles(db.client(), db.name());
    store.bindings = BindingCollections::open(db, &mut StartupObserver::new(Default::default()))
        .await
        .unwrap();
    store
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn fresh_binding_collections_then_indexes_admit_the_first_binding() {
    let (_, db, _) = fixture().await;
    assert_eq!(
        bootstrap::plan(&db).await.unwrap()["missing_collections"],
        5
    );
    assert!(db.list_collection_names().await.unwrap().is_empty());
    let bootstrap = apply_bootstrap(&db)
        .await
        .expect("bootstrap a fresh database");
    assert_eq!(bootstrap["created_collections"], 5);
    for &name in COLLECTIONS {
        let indexes = crate::store::schema::index_contract_v1::inspect_collection(&db, name)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(indexes.len(), 1);
        assert_eq!(indexes[0].get_str("name").unwrap(), "_id_");
        assert_eq!(
            db.collection::<Document>(name)
                .count_documents(doc! {})
                .await
                .unwrap(),
            0
        );
    }
    let old = serving_store(&db).await;
    let first = binding_fixture();
    assert!(old.save_binding(None, first.clone()).await.is_err());
    let indexes = startup_ddl::apply_binding_indexes_for_test(&db)
        .await
        .unwrap();
    assert_eq!(indexes["created_indexes"], 11);
    assert!(old.save_binding(None, first.clone()).await.is_err());
    let store = serving_store(&db).await;
    store.save_binding(None, first.clone()).await.unwrap();
    assert_eq!(
        store.find_by_key_hash(&first.key_sha256).await.unwrap(),
        Some(first)
    );
    assert_eq!(
        apply_bootstrap(&db).await.unwrap()["outcome"],
        "already_completed"
    );
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn partial_binding_collections_refuse_before_writing() {
    let (_, db, _) = fixture().await;
    db.create_collection(COLLECTIONS[0]).await.unwrap();
    assert_eq!(bootstrap::plan(&db).await.unwrap_err(), PARTIAL);
    assert_eq!(apply_bootstrap(&db).await.unwrap_err(), PARTIAL);
    assert_eq!(db.list_collection_names().await.unwrap(), [COLLECTIONS[0]]);
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable replica-set MongoDB"]
async fn upgraded_binding_collections_need_no_bootstrap() {
    let (_, db, _) = fixture().await;
    for &name in COLLECTIONS {
        db.create_collection(name).await.unwrap();
    }
    startup_ddl::apply_binding_indexes_for_test(&db)
        .await
        .unwrap();
    assert_eq!(
        bootstrap::plan(&db).await.unwrap()["missing_collections"],
        0
    );
    let first = binding_fixture();
    serving_store(&db)
        .await
        .save_binding(None, first.clone())
        .await
        .unwrap();
    assert_eq!(
        apply_bootstrap(&db).await.unwrap()["created_collections"],
        0
    );
    assert_eq!(
        serving_store(&db)
            .await
            .find_by_key_hash(&first.key_sha256)
            .await
            .unwrap(),
        Some(first)
    );
    db.drop().await.unwrap();
}

#[test]
fn bootstrap_authority_only_creates_its_five_namespaces() {
    let step = Step::parse(ID).unwrap();
    assert!(Step::ALL
        .windows(2)
        .any(|w| w == [step, Step::BindingIndexes]));
    for apply in [false, true] {
        let role = authority::role_for("fixture", apply, step);
        let privileges = role.get_array("privileges").unwrap();
        let grant = |collection: &str| {
            privileges
                .iter()
                .filter_map(|v| v.as_document())
                .find(|v| {
                    v.get_document("resource")
                        .unwrap()
                        .get_str("collection")
                        .unwrap()
                        == collection
                })
                .map(|v| v.get_array("actions").unwrap().as_slice())
        };
        assert_eq!(
            privileges.len(),
            2 + if apply { COLLECTIONS.len() } else { 0 }
        );
        assert_eq!(
            grant(""),
            Some([mongodb::bson::Bson::from("listCollections")].as_slice())
        );
        for name in COLLECTIONS {
            if apply {
                assert_eq!(
                    grant(name),
                    Some([mongodb::bson::Bson::from("createCollection")].as_slice())
                );
            } else {
                assert!(grant(name).is_none());
            }
        }
    }
}
