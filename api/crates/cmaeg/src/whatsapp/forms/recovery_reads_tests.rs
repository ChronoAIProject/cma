use super::test_fixture::*;
use crate::ingress::routing_store::test_server::Row;
use crate::interactions::InteractionStore;
use std::sync::Arc;

fn flow_store_with_replicas(
    f: &Fixture,
    replica_ids: impl IntoIterator<Item = String>,
) -> InteractionStore {
    let records = f
        .base
        .server
        .records
        .clone()
        .with_replica_discovery_ids(replica_ids);
    let providers = Arc::new(
        crate::providers::ProviderClient::new(
            crate::providers::ProviderRegistry::parse("[]").unwrap(),
            std::time::Duration::from_secs(1),
            std::time::Duration::from_secs(1),
            2,
        )
        .unwrap(),
    );
    InteractionStore::new(
        records,
        Arc::new(crate::ingress::routing_plan::fixture::keys()),
        providers,
    )
}

fn clone_flow_card(
    f: &Fixture,
    source_id: &str,
    named: bool,
    mutate: impl FnOnce(&mut serde_json::Value, &str),
) -> String {
    let new_id = uuid::Uuid::new_v4().to_string();
    let keys = crate::ingress::routing_plan::fixture::keys();
    let mut flows = f.base.server.memory.flows.lock().unwrap();
    let source = flows.get(source_id).unwrap().clone();
    let opened = if named {
        cmaeg_core::seal::open_consumer_interaction(&keys, source_id, &source.blob)
    } else {
        cmaeg_core::seal::open_interaction(&keys, source_id, &source.blob)
    }
    .unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
    value["id"] = serde_json::json!(new_id);
    mutate(&mut value, &new_id);
    let bytes = serde_json::to_vec(&value).unwrap();
    let blob = if named {
        cmaeg_core::seal::seal_consumer_interaction(&keys, &new_id, &bytes)
    } else {
        cmaeg_core::seal::seal_interaction(&keys, &new_id, &bytes)
    }
    .unwrap();
    flows.insert(
        new_id.clone(),
        Row {
            owner: source.owner,
            blob,
            expiry: i64::MAX,
            version: source.version,
        },
    );
    new_id
}

#[tokio::test]
async fn whatsapp_flow_recovery_narrows_reads_and_single_gets_eligible_cards() {
    // Case 1: ConfirmedUnbound card (default consumer) + v1 prepared + replica + superseded/expired.
    let f = Fixture::new(false).await;
    let card = f.ready().await;
    let v1_id = uuid::Uuid::new_v4().to_string();
    let replica_id = uuid::Uuid::new_v4().to_string();
    {
        let mut flows = f.base.server.memory.flows.lock().unwrap();
        let owner = f.base.channel.definition.owner.subject.clone();
        flows.insert(
            v1_id.clone(),
            Row {
                owner: owner.clone(),
                blob: vec![1],
                expiry: i64::MAX,
                version: 1,
            },
        );
        flows.insert(
            replica_id.clone(),
            Row {
                owner,
                blob: vec![2],
                expiry: i64::MAX,
                version: 5,
            },
        );
    }

    // Trigger lost ack on bind so `card` stays at ConfirmedUnbound.
    f.base.server.fault_after(card.id.clone(), true, true, 1);
    assert!(f.commit(&card, "commit").await.is_err());

    let superseded_id = clone_flow_card(&f, &card.id, false, |v, _| {
        v["superseded"] = serde_json::json!(true);
    });
    let expired_id = clone_flow_card(&f, &card.id, false, |v, _| {
        v["expires_at"] =
            serde_json::json!(crate::interactions::whatsapp_native_fixture::now() - 10);
    });

    let store = flow_store_with_replicas(&f, [replica_id.clone()]);
    f.base.server.memory.flow_reads.lock().unwrap().clear();

    let page = store.whatsapp_flow_recovery_page(None).await.unwrap();
    assert_eq!(
        page.cards,
        vec![(card.id.clone(), f.base.channel.id.to_string())]
    );
    let reads = f.base.server.memory.flow_reads.lock().unwrap().clone();
    assert_eq!(reads.get(&v1_id).copied().unwrap_or(0), 0);
    assert_eq!(reads.get(&replica_id).copied().unwrap_or(0), 0);
    assert_eq!(reads.get(&card.id).copied(), Some(1));
    assert_eq!(reads.get(&superseded_id).copied(), Some(1));
    assert_eq!(reads.get(&expired_id).copied(), Some(1));

    // Case 2: Named-consumer Bound card with unadmitted pending vs already-admitted pending.
    let named = Fixture::new(true).await;
    let bound_card = named.ready().await;
    named.commit(&bound_card, "commit").await.unwrap();
    let callback = named.callback(&bound_card);
    named
        .base
        .store
        .consume_whatsapp_flow(&named.base.channel, &callback)
        .await
        .unwrap();

    named.base.server.memory.flow_reads.lock().unwrap().clear();
    let page = named
        .base
        .store
        .whatsapp_flow_recovery_page(None)
        .await
        .unwrap();
    assert_eq!(
        page.cards,
        vec![(bound_card.id.clone(), named.base.channel.id.to_string())]
    );
    assert_eq!(
        named
            .base
            .server
            .memory
            .flow_reads
            .lock()
            .unwrap()
            .get(&bound_card.id)
            .copied(),
        Some(1)
    );

    named
        .base
        .store
        .whatsapp_flow_admitted(&bound_card.id)
        .await
        .unwrap();
    named.base.server.memory.flow_reads.lock().unwrap().clear();
    let after_admitted = named
        .base
        .store
        .whatsapp_flow_recovery_page(None)
        .await
        .unwrap();
    assert!(after_admitted.cards.is_empty());
    assert_eq!(
        named
            .base
            .server
            .memory
            .flow_reads
            .lock()
            .unwrap()
            .get(&bound_card.id)
            .copied(),
        Some(1)
    );
}

#[tokio::test]
async fn whatsapp_flow_recovery_preserves_raw_pagination_cursor_when_filtered() {
    let f = Fixture::new(false).await;
    f.base.server.memory.flows.lock().unwrap().clear();
    let mut ids = Vec::with_capacity(34);
    let mut replica_ids = Vec::new();
    for idx in 1..=34_u16 {
        let id = format!("00000000-0000-4000-8000-{idx:012x}");
        let is_replica = idx % 2 == 0;
        if is_replica {
            replica_ids.push(id.clone());
        }
        f.base.server.memory.flows.lock().unwrap().insert(
            id.clone(),
            Row {
                owner: f.base.channel.definition.owner.subject.clone(),
                blob: vec![1],
                expiry: i64::MAX,
                version: if is_replica { 4 } else { 1 },
            },
        );
        ids.push(id);
    }
    let store = flow_store_with_replicas(&f, replica_ids);
    f.base.server.memory.flow_reads.lock().unwrap().clear();

    let first = store.whatsapp_flow_recovery_page(None).await.unwrap();
    assert!(first.cards.is_empty());
    assert_eq!(first.next.as_deref(), Some(ids[31].as_str()));
    assert!(f.base.server.memory.flow_reads.lock().unwrap().is_empty());

    let second = store
        .whatsapp_flow_recovery_page(first.next.as_deref())
        .await
        .unwrap();
    assert!(second.cards.is_empty());
    assert!(second.next.is_none());
    assert!(f.base.server.memory.flow_reads.lock().unwrap().is_empty());
}
