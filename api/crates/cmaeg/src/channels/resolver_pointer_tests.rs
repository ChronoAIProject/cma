use super::*;
use crate::ingress::routing_plan::fixture;

#[tokio::test]
async fn pointer_proof_is_bound_to_the_exact_resolver_dependencies_without_a_cycle() {
    let keys = Arc::new(fixture::keys());
    let records = Arc::new(RecordClient::new("http://127.0.0.1:9", "pointer-fixture").unwrap());
    let resolver = ChannelResolver::new(records.clone(), keys.clone(), Default::default());
    let record_id: cmaeg_core::ids::RecordId = uuid::Uuid::new_v4().to_string().parse().unwrap();
    let pointer = ChannelPointer {
        v: 1,
        record_url: records.record_url(record_id.as_str()).unwrap().to_string(),
        record_id,
    };
    let id = pointer.seal_id(&keys).unwrap();
    let proof = resolver
        .validated_pointer(id.as_str(), PointerRead::Current)
        .unwrap();
    assert!(proof.belongs_to(&resolver.clone()));
    for other in [
        ChannelResolver::new(Arc::new((*records).clone()), keys, Default::default()),
        ChannelResolver::new(records, Arc::new(fixture::keys()), Default::default()),
    ] {
        assert!(matches!(
            other.fetch(proof.clone(), false).await,
            Err(ResolveError::Tampered)
        ));
    }
    let weak = Arc::downgrade(&resolver.inner);
    drop(resolver);
    assert!(weak.upgrade().is_none());
    assert_eq!(proof.id(), &id);
}

#[tokio::test]
async fn a_plain_present_entry_cannot_supply_pointer_authority() {
    let keys = Arc::new(fixture::keys());
    let records = Arc::new(RecordClient::new("http://127.0.0.1:9", "pointer-fixture").unwrap());
    let resolver = ChannelResolver::new(records, keys, Default::default());
    let request = fixture::request(|_| {}, fixture::message("hello"));
    let id = request.channel.id.to_string();
    resolver.inner.cache.insert(
        id.clone(),
        CacheEntry::Present(
            request.channel,
            Instant::now() + std::time::Duration::from_secs(60),
        ),
        None,
    );
    assert_eq!(
        resolver.resolve_current(&id).await.unwrap_err(),
        ResolveError::Tampered
    );
}
