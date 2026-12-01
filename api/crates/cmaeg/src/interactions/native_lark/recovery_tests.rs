use super::super::fixture::*;
use crate::ingress::routing_store::test_server::Row;
use crate::interactions::InteractionStore;
use cmaeg_core::{channel::LarkRegion, seal::seal_connection};
use std::sync::Arc;

fn interaction_store_with_replicas(
    f: &Fixture,
    replica_ids: impl IntoIterator<Item = String>,
) -> InteractionStore {
    let records = f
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

#[tokio::test]
async fn native_lark_recovery_narrows_reads_and_single_gets_surviving_candidates() {
    for named in [false, true] {
        let f = Fixture::new(named, false, LarkRegion::Lark).await;
        let v1_prepared = f.card(false, false).await;
        let v2_bound = f.card(false, true).await;

        let eligible = f.card(false, true).await;
        f.store
            .consume_native_lark(&f.channel, &f.callback(&eligible, "elig", 0))
            .await
            .unwrap();

        let admitted = f.card(false, true).await;
        f.store
            .consume_native_lark(&f.channel, &f.callback(&admitted, "adm", 0))
            .await
            .unwrap();
        f.store
            .native_lark_admitted(&admitted.card.id)
            .await
            .unwrap();

        let superseded = f.card(false, true).await;
        f.store
            .consume_native_lark(&f.channel, &f.callback(&superseded, "sup", 0))
            .await
            .unwrap();
        let (mut sup_card, sup_ver) = f.store.load(&superseded.card.id).await.unwrap();
        sup_card.superseded = true;
        f.store.save(&sup_card, Some(sup_ver)).await.unwrap();

        let expired = f.card(false, true).await;
        f.store
            .consume_native_lark(&f.channel, &f.callback(&expired, "exp", 0))
            .await
            .unwrap();
        {
            let mut rows = f.server.memory.rows.lock().unwrap();
            let row = rows.get_mut(&expired.card.id).unwrap();
            let keys = crate::ingress::routing_plan::fixture::keys();
            let opened = if named {
                cmaeg_core::seal::open_consumer_interaction(&keys, &expired.card.id, &row.blob)
            } else {
                cmaeg_core::seal::open_interaction(&keys, &expired.card.id, &row.blob)
            }
            .unwrap();
            let mut value: serde_json::Value = serde_json::from_slice(&opened.payload).unwrap();
            value["expires_at"] = serde_json::json!(now() - 10);
            let bytes = serde_json::to_vec(&value).unwrap();
            row.blob = if named {
                cmaeg_core::seal::seal_consumer_interaction(&keys, &expired.card.id, &bytes)
            } else {
                cmaeg_core::seal::seal_interaction(&keys, &expired.card.id, &bytes)
            }
            .unwrap();
        }

        let wrong_prefix_id = uuid::Uuid::new_v4().to_string();
        let wrong_prefix_blob = seal_connection(
            &crate::ingress::routing_plan::fixture::keys(),
            &wrong_prefix_id,
            br#"{"native_lark":{"pending":{"admitted":false}}}"#,
        )
        .unwrap();
        let replica_id = uuid::Uuid::new_v4().to_string();
        {
            let mut rows = f.server.memory.rows.lock().unwrap();
            rows.insert(
                wrong_prefix_id.clone(),
                Row {
                    owner: f.channel.definition.owner.subject.clone(),
                    blob: wrong_prefix_blob,
                    expiry: now() + 86_400,
                    version: 3,
                },
            );
            rows.insert(
                replica_id.clone(),
                Row {
                    owner: f.channel.definition.owner.subject.clone(),
                    blob: vec![1, 2, 3],
                    expiry: now() + 86_400,
                    version: 5,
                },
            );
        }

        let store = interaction_store_with_replicas(&f, [replica_id.clone()]);
        f.server.memory.interaction_reads.lock().unwrap().clear();

        let page = store.native_lark_recovery_page(None).await.unwrap();
        assert_eq!(
            page.cards,
            vec![(eligible.card.id.clone(), f.channel.id.to_string())]
        );
        assert!(page.next.is_none());

        let reads = f.server.memory.interaction_reads.lock().unwrap().clone();
        assert_eq!(reads.get(&v1_prepared.card.id).copied().unwrap_or(0), 0);
        assert_eq!(reads.get(&v2_bound.card.id).copied().unwrap_or(0), 0);
        assert_eq!(reads.get(&replica_id).copied().unwrap_or(0), 0);
        assert_eq!(reads.get(&eligible.card.id).copied(), Some(1));
        assert_eq!(reads.get(&admitted.card.id).copied(), Some(1));
        assert_eq!(reads.get(&superseded.card.id).copied(), Some(1));
        assert_eq!(reads.get(&expired.card.id).copied(), Some(1));
        assert_eq!(reads.get(&wrong_prefix_id).copied(), Some(1));
    }
}

#[tokio::test]
async fn native_lark_recovery_preserves_raw_pagination_cursor_when_page_is_filtered() {
    let f = Fixture::new(false, false, LarkRegion::Lark).await;
    f.server.memory.rows.lock().unwrap().clear();
    let mut ids = Vec::with_capacity(34);
    let mut replica_ids = Vec::new();
    for idx in 1..=34_u16 {
        let id = format!("00000000-0000-4000-8000-{idx:012x}");
        let is_replica = idx % 2 == 0;
        if is_replica {
            replica_ids.push(id.clone());
        }
        f.server.memory.rows.lock().unwrap().insert(
            id.clone(),
            Row {
                owner: f.channel.definition.owner.subject.clone(),
                blob: vec![1],
                expiry: now() + 86_400,
                version: if is_replica { 4 } else { 2 },
            },
        );
        ids.push(id);
    }
    let store = interaction_store_with_replicas(&f, replica_ids);
    f.server.memory.interaction_reads.lock().unwrap().clear();

    let first = store.native_lark_recovery_page(None).await.unwrap();
    assert!(first.cards.is_empty());
    assert_eq!(first.next.as_deref(), Some(ids[31].as_str()));
    assert!(f.server.memory.interaction_reads.lock().unwrap().is_empty());

    let second = store
        .native_lark_recovery_page(first.next.as_deref())
        .await
        .unwrap();
    assert!(second.cards.is_empty());
    assert!(second.next.is_none());
    assert!(f.server.memory.interaction_reads.lock().unwrap().is_empty());
}
