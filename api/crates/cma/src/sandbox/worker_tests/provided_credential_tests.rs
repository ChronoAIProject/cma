use super::harness::fenced_mongo::Fixture;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::credential::ManagedSandboxCredentials;
use crate::sandbox::SandboxCredentialCustody;
use crate::store::MongoSandboxCredentialStore;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::binding::ProvidedCredential;
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCredentialAuthority, SandboxCredentialSource, SandboxHome,
    SandboxWorkState,
};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeScope};
use mongodb::bson::doc;

pub(super) async fn assert_aged_provided_custody_stays_active(
    fixture: &Fixture,
    worker: &SandboxWorker,
    routing: &DispatchRouting,
    scope: &WorkScope<'_>,
    harness: &Harness,
) {
    let now_ms = fixture
        .store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(now_ms).unwrap());
    let at = rfc3339_at(now);
    let mut sandbox = harness.create().await;
    sandbox.status = SandboxStatus::Active;
    sandbox.updated_at = at.clone();
    sandbox.work = SandboxWorkState::settled(at.clone());
    sandbox.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_id: "credential-test-runtime".into(),
        runtime_version: runtime_image(),
        provision_generation: Some(3),
        bound_at: at,
    });
    sandbox.lifecycle.runtime_generation_high_water = 3;
    bind_credential_fixture_home(&mut sandbox);

    let key = ProvidedCredential::new("nyx_fixture_supplied_credential".into()).unwrap();
    let mut material = ManagedSandboxCredentials::provided_material(
        &sandbox.id,
        &sandbox.owner,
        &sandbox.credential.effective_reaches(),
        &key,
    )
    .unwrap();
    material.authority.issued_at = rfc3339_at(now - Duration::from_secs(31 * 86_400));
    let key_sha256 = key.sha256();
    assert_eq!(
        material.source,
        SandboxCredentialSource::Provided {
            key_sha256: key_sha256.clone()
        }
    );
    assert_eq!(
        material.authority.provider_key_id,
        format!("provided-{key_sha256}")
    );
    sandbox.credential.source = material.source.clone();
    sandbox.credential.key_generation = material.authority.generation;
    sandbox.credential.current = Some(material.authority.clone());
    sandbox.credential.delivered = true;
    fixture.store.create_sandbox(sandbox.clone()).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
    assert!(scope.buckets.contains(&shard));
    let qualified = fixture
        .rows
        .update_one(
            doc! { "_id": sandbox.id.as_str() },
            doc! { "$set": { "owner_epoch": 2_i64, "shard_id": i32::from(shard) } },
        )
        .await
        .unwrap();
    assert_eq!(qualified.matched_count, 1);

    let custody = MongoSandboxCredentialStore::open_maintenance_fixture(
        &fixture.client,
        &fixture.rows.namespace().db,
    )
    .await;
    custody.insert(material.clone()).await.unwrap();
    harness.credentials.restore(material.clone());
    assert_unmanaged_custody_stays_active(
        fixture,
        worker,
        routing,
        scope,
        &sandbox,
        &material.authority,
    )
    .await;
    let stored = custody
        .get(&sandbox.id, material.authority.generation)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.owner, sandbox.owner);
    assert_eq!(stored.source, sandbox.credential.source);
    assert_eq!(stored.authority, material.authority);
    assert!(stored.matches_source());
    assert_eq!(stored.value.expose(), key.expose());
    assert!(harness.actions.snapshot().is_empty());
}

pub(super) fn bind_credential_fixture_home(sandbox: &mut Sandbox) {
    let mut home = SandboxHome::reserve(
        &sandbox.id,
        HomeVolumePolicy {
            mode: Default::default(),
            storage_class: "fixture-storage".into(),
            capacity_gib: 64,
            template_name: "fixture-template".into(),
            template_generation: "fixture-generation".into(),
        },
    )
    .unwrap();
    home.request.scope =
        Some(HomeVolumeScope::from_authority("fixture-storage", &[sandbox.id.as_str()]).unwrap());
    home.bind(HomeVolumeReceipt {
        volume_id: home.request.volume_id.clone(),
        request_sha256: home.request.computed_sha256(),
        storage_reference: format!("fixture-home-{}", sandbox.id),
        storage_generation: "fixture-generation".into(),
        native_authority: None,
    })
    .unwrap();
    sandbox.lifecycle.home = Some(Box::new(home));
}

pub(super) async fn assert_unmanaged_custody_stays_active(
    fixture: &Fixture,
    worker: &SandboxWorker,
    routing: &DispatchRouting,
    scope: &WorkScope<'_>,
    delivered: &Sandbox,
    authority: &SandboxCredentialAuthority,
) {
    assert!(!delivered.credential.source.is_managed());
    assert_eq!(delivered.credential.current.as_ref(), Some(authority));
    assert!(delivered.credential.pending.is_none());
    assert!(!fixture
        .store
        .due_credential_deliveries(scope, None, 50)
        .await
        .unwrap()
        .iter()
        .any(|(row, _)| row.id == delivered.id));
    assert_eq!(
        worker.run_due_in(SystemTime::now(), routing).await.unwrap(),
        0
    );
    let row = fixture
        .store
        .get_sandbox(&delivered.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SandboxStatus::Active);
    assert_eq!(row.credential, delivered.credential);
    assert_eq!(row.runtime, delivered.runtime);
}
