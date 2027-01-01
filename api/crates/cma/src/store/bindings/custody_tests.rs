use super::mongo_tests::{binding, fixture, NOW};
use super::*;
use crate::sandbox::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::store::sandbox_credentials::binding::{Passed, Supplied};
use crate::store::{AuthEncryptionKey, MongoSandboxCredentialStore};
use base64::Engine;
use cma_core_store::binding_credentials::{
    BindingCredentialError, BindingCredentials, SuppliedVault, SuppliedView,
};
use cma_core_store::credential_custody::CredentialRow;
use layer2_core::sandbox::binding::{
    BindingCredentialCustody, BindingState, BindingWork, ProvidedCredential,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{spec::BinarySubtype, Binary};
use mongodb::Client;
use ring::rand::{SecureRandom, SystemRandom};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

async fn open_custody(client: &Client, database: &str) -> MongoSandboxCredentialStore {
    let mut bytes = [0; 32];
    SystemRandom::new().fill(&mut bytes).unwrap();
    let encryption =
        AuthEncryptionKey::from_base64(&base64::engine::general_purpose::STANDARD.encode(bytes))
            .unwrap();
    MongoSandboxCredentialStore::open(client, database, "binding-custody-test", &encryption)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn binding_custody_cas_retirement_and_late_request_cannot_resurrect_key() {
    let (client, database, store) = fixture().await;
    let custody = Arc::new(open_custody(&client, &database).await);
    let store = Arc::new(store);
    let controller = MongoBindingCredentials::new(store.clone(), custody.clone());
    let key = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    let mut value = binding();
    value.key_sha256 = key.sha256();
    store.save_binding(None, value.clone()).await.unwrap();
    controller.retain_binding(&value, &key).await.unwrap();
    let original = custody.get(&value.sandbox_id, 1).await.unwrap().unwrap();
    controller.retain_binding(&value, &key).await.unwrap();
    assert_eq!(
        custody
            .get(&value.sandbox_id, 1)
            .await
            .unwrap()
            .unwrap()
            .authority,
        original.authority
    );
    let wrong = ProvidedCredential::new(format!("nyx_{}", uuid::Uuid::new_v4().simple())).unwrap();
    assert!(controller.retain_binding(&value, &wrong).await.is_err());
    assert!(controller
        .forget_binding(&value, &value.sandbox_id)
        .await
        .is_err());
    assert_eq!(
        custody
            .get(&value.sandbox_id, 1)
            .await
            .unwrap()
            .unwrap()
            .value
            .expose(),
        key.expose()
    );
    let serialized = client
        .database(&database)
        .collection::<mongodb::bson::Document>("sandbox_credentials")
        .find_one(doc! {})
        .await
        .unwrap()
        .unwrap();
    assert!(!format!("{serialized:?}").contains(key.expose()));
    let mut retired = value.clone();
    retired.state = BindingState::Retired;
    retired.work = BindingWork::RetireCurrentSandbox;
    retired.advance_revision(NOW.into()).unwrap();
    store
        .save_binding(Some(value.revision), retired.clone())
        .await
        .unwrap();
    controller
        .forget_binding(&retired, &retired.sandbox_id)
        .await
        .unwrap();
    assert!(controller.retain_binding(&value, &key).await.is_err());
    assert!(controller.retain_binding(&retired, &key).await.is_err());
    assert!(custody.get(&value.sandbox_id, 1).await.unwrap().is_none());
    // No Sandbox aggregate ever existed: cleanup still removed its reservation's key.
    controller
        .forget_binding(&retired, &retired.sandbox_id)
        .await
        .unwrap();
    client.database(&database).drop().await.unwrap();
}

/// The vault of the application, which counts how often it opens a secret.
struct Counted<'a> {
    vault: Supplied<'a>,
    opened: &'a AtomicUsize,
}

impl<'a> SuppliedVault for Counted<'a> {
    type Sealed = <Supplied<'a> as SuppliedVault>::Sealed;
    type Opened = Passed<'a>;

    fn usable(credential: &Passed<'a>) -> bool {
        Supplied::usable(credential)
    }

    fn seal(&self, credential: &Passed<'a>) -> Option<CredentialRow<Self::Sealed>> {
        self.vault.seal(credential)
    }

    fn open(&self, row: CredentialRow<Self::Sealed>) -> Option<Passed<'a>> {
        self.opened.fetch_add(1, Ordering::Relaxed);
        self.vault.open(row)
    }

    fn view<'c>(credential: &'c Passed<'a>) -> SuppliedView<'c> {
        Supplied::view(credential)
    }

    fn same_secret(left: &Passed<'a>, right: &Passed<'a>) -> bool {
        Supplied::same_secret(left, right)
    }
}

/// Every stored credential, by its name.
async fn stored(rows: &Collection<Document>) -> Vec<Document> {
    let found = rows.find(doc! {}).sort(doc! {"_id": 1}).await.unwrap();
    found.try_collect().await.unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn binding_custody_removes_a_damaged_secret_of_its_owner_and_opens_none() {
    let (client, database, _store) = fixture().await;
    let custody = open_custody(&client, &database).await;
    let raw = client
        .database(&database)
        .collection::<Document>("sandbox_credentials");
    let (damaged, mut other) = (binding(), binding());
    other.sandbox_id = SandboxId::generate();
    assert_ne!(damaged.sandbox_id, other.sandbox_id);
    let mut session = client.start_session().await.unwrap();
    for binding in [&damaged, &other] {
        let key = format!("nyx_{}", uuid::Uuid::new_v4().simple());
        let key = ProvidedCredential::new(key).unwrap();
        let material = ManagedSandboxCredentials::binding_material(binding, &key).unwrap();
        custody
            .retain_binding_material(&database, &material, &mut session)
            .await
            .unwrap();
    }

    // Change one byte of the sealed secret, so that nobody can open it again.
    let place = doc! {"sandbox_id": damaged.sandbox_id.as_str()};
    let mut row = raw.find_one(place.clone()).await.unwrap().unwrap();
    let sealed = row.get_document_mut("value").unwrap();
    let mut secret = sealed.get_binary_generic("ciphertext").unwrap().clone();
    secret[0] ^= 1;
    let secret = Binary {
        subtype: BinarySubtype::Generic,
        bytes: secret,
    };
    sealed.insert("ciphertext", secret);
    raw.replace_one(place.clone(), &row).await.unwrap();
    assert!(custody.get(&damaged.sandbox_id, 1).await.is_err());
    let before = stored(&raw).await;
    assert_eq!(before.len(), 2);

    let opened = AtomicUsize::new(0);
    let BindingCredentials {
        materials, vault, ..
    } = custody.of_binding(&database);
    let credentials = BindingCredentials {
        materials,
        vault: Counted {
            vault,
            opened: &opened,
        },
        database: &database,
    };

    let stranger = SubjectId::new("another-owner");
    session.start_transaction().await.unwrap();
    let refused = credentials
        .forget(&mut session, &damaged.sandbox_id, &stranger)
        .await;
    assert!(matches!(refused, Err(BindingCredentialError::Conflict)));
    // Commit what the refused removal wrote: nothing.
    session.commit_transaction().await.unwrap();
    assert_eq!(stored(&raw).await, before);

    session.start_transaction().await.unwrap();
    credentials
        .forget(&mut session, &damaged.sandbox_id, &damaged.owner)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let after = stored(&raw).await;
    let others: Vec<_> = before
        .into_iter()
        .filter(|row| row.get_str("sandbox_id").unwrap() == other.sandbox_id.as_str())
        .collect();
    assert_eq!(others.len(), 1);
    assert_eq!(after, others);
    assert_eq!(opened.load(Ordering::Relaxed), 0);
    client.database(&database).drop().await.unwrap();
}
