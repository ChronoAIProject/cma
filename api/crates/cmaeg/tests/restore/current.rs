//! Fresh storage identity is required even when channel decoding can be reused.
use super::support::Fixture;
use cmaeg::{channels::resolver::ResolveError, ChannelCacheConfig};
use cmaeg_core::channel::Secret;
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

#[tokio::test]
async fn identical_current_reads_reuse_the_channel_and_restore_refreshes_loaded_at() {
    let mut fixture = Fixture::new(ChannelCacheConfig {
        ttl: Duration::from_millis(1),
        ..Default::default()
    })
    .await;
    let cached = fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    for expected in 2..=4 {
        let current = fixture
            .resolver
            .resolve_current(fixture.id.as_str())
            .await
            .unwrap();
        assert_eq!(current.definition, cached.definition);
        assert_eq!(current.pointer, cached.pointer);
        assert_eq!(current.consumer_keys, cached.consumer_keys);
        assert_eq!(current.version, cached.version);
        assert!(Arc::ptr_eq(&current, &cached));
        assert_eq!(current.loaded_at, cached.loaded_at);
        assert_eq!(fixture.server.count(), expected);
        assert_eq!(fixture.resolver.cache_len(), 1);
    }
    let restored = fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    assert!(restored.loaded_at > cached.loaded_at);
    assert!(!Arc::ptr_eq(&restored, &cached));
    assert_eq!(fixture.server.count(), 5);
    fixture.server.stop().await;
}

#[tokio::test]
async fn same_version_changed_ciphertext_revalidates_credentials_and_definition() {
    let mut fixture = Fixture::new(Default::default()).await;
    fixture.definition.secrets.provider_credential = Some(Secret::new("original-provider-fixture"));
    fixture.store(1);
    let before = fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    assert!(before.definition.secrets.provider_credential.is_some());
    fixture.definition.secrets.provider_credential = Some(Secret::new("rotated-provider-fixture"));
    fixture.store(1);
    let current = fixture
        .resolver
        .resolve_current(fixture.id.as_str())
        .await
        .unwrap();
    assert_eq!(current.version, 1);
    assert_eq!(
        current
            .definition
            .secrets
            .provider_credential
            .as_ref()
            .unwrap()
            .as_str(),
        "rotated-provider-fixture"
    );
    fixture.definition.secrets.provider_credential = None;
    fixture.definition.owner.subject = "replacement-owner".into();
    fixture.store(1);
    let revoked = fixture
        .resolver
        .resolve_current(fixture.id.as_str())
        .await
        .unwrap();
    assert!(revoked.definition.secrets.provider_credential.is_none());
    assert_eq!(revoked.definition.owner.subject, "replacement-owner");
    fixture.definition.profile_digest = format!("sha256:{}", "f".repeat(64));
    fixture.store(1);
    assert_eq!(
        fixture
            .resolver
            .resolve_current(fixture.id.as_str())
            .await
            .unwrap_err(),
        ResolveError::InvalidDefinition
    );
    assert_eq!(fixture.server.count(), 4);
    fixture.server.stop().await;
}

#[tokio::test]
async fn changed_transport_version_with_identical_ciphertext_keeps_the_new_version() {
    let mut fixture = Fixture::new(Default::default()).await;
    fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    fixture
        .server
        .state
        .record
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .1 = 2;
    let current = fixture
        .resolver
        .resolve_current(fixture.id.as_str())
        .await
        .unwrap();
    assert_eq!(current.version, 2);
    assert_eq!(current.definition.version, 2);
    assert_eq!(fixture.server.count(), 2);
    fixture.server.stop().await;
}

#[tokio::test]
async fn cached_decoding_never_masks_missing_unavailable_or_corrupt_current_storage() {
    let mut fixture = Fixture::new(Default::default()).await;
    fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    let original = fixture.server.state.record.lock().unwrap().clone();
    fixture.server.state.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        fixture
            .resolver
            .resolve_current(fixture.id.as_str())
            .await
            .unwrap_err(),
        ResolveError::Unavailable
    );
    fixture.server.state.fail.store(false, Ordering::SeqCst);
    *fixture.server.state.record.lock().unwrap() = None;
    assert_eq!(
        fixture
            .resolver
            .resolve_current(fixture.id.as_str())
            .await
            .unwrap_err(),
        ResolveError::NotFound
    );
    *fixture.server.state.record.lock().unwrap() = original;
    fixture
        .server
        .state
        .record
        .lock()
        .unwrap()
        .as_mut()
        .unwrap()
        .0[0] ^= 1;
    assert_eq!(
        fixture
            .resolver
            .resolve_current(fixture.id.as_str())
            .await
            .unwrap_err(),
        ResolveError::InvalidDefinition
    );
    assert_eq!(fixture.server.count(), 4);
    fixture.server.stop().await;
}

#[tokio::test]
async fn decoding_identity_includes_the_sealed_pointer_and_record_binding() {
    let mut fixture = Fixture::new(Default::default()).await;
    let cached = fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    let mut pointer = cached.pointer.clone();
    let alternate = pointer.seal_id(&fixture.keys).unwrap();
    assert_ne!(alternate, fixture.id);
    let current = fixture
        .resolver
        .resolve_current(alternate.as_str())
        .await
        .unwrap();
    assert_eq!(current.id, alternate);
    assert_eq!(current.pointer, cached.pointer);
    pointer.record_id = uuid::Uuid::new_v4().to_string().parse().unwrap();
    pointer.record_url = fixture
        .records
        .record_url(pointer.record_id.as_str())
        .unwrap()
        .to_string();
    let rebound = pointer.seal_id(&fixture.keys).unwrap();
    assert_eq!(
        fixture
            .resolver
            .resolve_current(rebound.as_str())
            .await
            .unwrap_err(),
        ResolveError::InvalidDefinition
    );
    assert_eq!(fixture.server.count(), 3);
    assert_eq!(fixture.resolver.cache_len(), 1);
    fixture.server.stop().await;
}

#[tokio::test]
async fn current_reads_do_not_create_cache_entries_or_extend_a_cached_snapshot() {
    let mut fixture = Fixture::new(ChannelCacheConfig {
        max_entries: 1,
        ..Default::default()
    })
    .await;
    let mut current = fixture
        .resolver
        .resolve_current(fixture.id.as_str())
        .await
        .unwrap();
    assert_eq!(fixture.resolver.cache_len(), 0);
    let original = current.definition.clone();
    Arc::make_mut(&mut current)
        .definition
        .secrets
        .provider_credential = Some(Secret::new("caller-local-fixture"));
    let cached = fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    assert_eq!(cached.definition, original);
    fixture
        .resolver
        .resolve_current(fixture.id.as_str())
        .await
        .unwrap();
    assert!(Arc::ptr_eq(
        &cached,
        &fixture.resolver.resolve(fixture.id.as_str()).await.unwrap()
    ));
    assert_eq!(fixture.resolver.cache_len(), 1);
    fixture.resolver.invalidate(fixture.id.as_str());
    fixture
        .resolver
        .resolve_current(fixture.id.as_str())
        .await
        .unwrap();
    assert_eq!(fixture.resolver.cache_len(), 0);
    assert_eq!(fixture.server.count(), 4);
    fixture.server.stop().await;
}

#[tokio::test]
async fn a_tampered_cached_channel_id_cannot_reuse_its_pointer_proof() {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let mut fixture = Fixture::new(Default::default()).await;
    fixture.resolver.resolve(fixture.id.as_str()).await.unwrap();
    let mut parts: Vec<_> = fixture.id.as_str().split('.').map(str::to_owned).collect();
    let mut ciphertext = URL_SAFE_NO_PAD.decode(&parts[3]).unwrap();
    ciphertext[12] ^= 1;
    parts[3] = URL_SAFE_NO_PAD.encode(ciphertext);
    assert_eq!(
        fixture
            .resolver
            .resolve_current(&parts.join("."))
            .await
            .unwrap_err(),
        ResolveError::Tampered
    );
    assert_eq!(fixture.server.count(), 1);
    fixture.server.stop().await;
}

#[tokio::test]
async fn a_cached_retained_origin_pointer_reads_only_the_configured_store() {
    use cmaeg::channels::resolver::ChannelResolver;
    let mut fixture = Fixture::new(Default::default()).await;
    let mut earlier = super::support::FakeRecords::start().await;
    let records = Arc::new(
        (*fixture.records)
            .clone()
            .with_retained_origins(&[earlier.base.clone()])
            .unwrap(),
    );
    let resolver = ChannelResolver::new(records, fixture.keys.clone(), Default::default());
    let mut pointer = fixture.id.open(&fixture.keys).unwrap().payload;
    pointer.record_url = format!(
        "{}/api/v1/gateway/channel-records/{}",
        earlier.base, pointer.record_id
    );
    let id = pointer.seal_id(&fixture.keys).unwrap();
    let restored = resolver.resolve(id.as_str()).await.unwrap();
    for _ in 0..2 {
        let current = resolver.resolve_current(id.as_str()).await.unwrap();
        assert_eq!(current.id, id);
        assert_eq!(current.pointer, restored.pointer);
        assert!(Arc::ptr_eq(&current, &restored));
        assert_eq!(current.loaded_at, restored.loaded_at);
    }
    assert_eq!(fixture.server.count(), 3);
    assert_eq!(earlier.count(), 0);
    assert_eq!(
        fixture
            .resolver
            .resolve_current(id.as_str())
            .await
            .unwrap_err(),
        ResolveError::Tampered
    );
    assert_eq!(fixture.server.count(), 3);
    assert_eq!(earlier.count(), 0);
    fixture.server.stop().await;
    earlier.stop().await;
}
