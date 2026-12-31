use cma_core_store::{sandbox_colors::COLLECTION, CoreStore};
use layer2_core::sandbox::colors::{OwnerSandboxColors, SandboxColor, SandboxColorStore};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::{SandboxId, SubjectId};

#[tokio::test]
#[ignore = "requires disposable Mongo fixture"]
async fn palettes_survive_reopen_compare_and_set_and_isolate_owners() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("cma_colors_{}", uuid::Uuid::new_v4().simple()));
    database.create_collection(COLLECTION).await.unwrap();
    let owner = SubjectId::new("colour-owner");
    let other = SubjectId::new("colour-other");
    let blue = SandboxColor::parse("#2f96fa").unwrap();
    let green = SandboxColor::parse("#62d079").unwrap();
    let first = SandboxId("sbx_first".into());
    let second = SandboxId("sbx_second".into());
    let store = CoreStore::new(database.clone());
    store
        .record(&owner, 0, &[(first.clone(), blue)])
        .await
        .unwrap();
    assert_eq!(
        store.record(&owner, 0, &[(second.clone(), green)]).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.record(&owner, 2, &[(second.clone(), green)]).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.record(&owner, 1, &[(first.clone(), green)]).await,
        Err(SandboxStoreError::Conflict)
    );
    store
        .record(&owner, 1, &[(second.clone(), green)])
        .await
        .unwrap();
    drop(store);

    let store = CoreStore::new(database.clone());
    let palette = store.owner_colors(&owner).await.unwrap();
    assert_eq!(palette.revision, 2);
    assert_eq!(palette.colors.get(&first), Some(&blue));
    assert_eq!(palette.colors.get(&second), Some(&green));
    assert_eq!(
        store.owner_colors(&other).await.unwrap(),
        OwnerSandboxColors::default()
    );
    database.drop().await.unwrap();
}
