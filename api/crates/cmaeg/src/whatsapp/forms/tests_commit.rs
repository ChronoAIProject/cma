use super::{service::FormPreparationState, test_fixture::*, Error};
use crate::delivery::intents::DeliveryOutcome;
use serde_json::json;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn preparation_reuses_one_slot_and_management_never_sends() {
    let f = Fixture::new(false).await;
    let card = f.prepare().await;
    assert_eq!(f.prepare().await.id, card.id);
    assert!(f
        .base
        .store
        .prepare_whatsapp_flow(
            &f.base.channel,
            &f.base.event,
            &message(),
            f.base.context.activity.clone(),
            "new-key",
            &f.forms.provisioner.store
        )
        .await
        .is_err());
    let pending = f
        .forms
        .status(&f.base.channel, &f.base.event)
        .await
        .unwrap();
    assert!(matches!(
        pending.state,
        FormPreparationState::Pending { .. }
    ));
    let card = f.ready().await;
    assert_eq!(f.management.creates.load(Ordering::SeqCst), 1);
    assert_eq!(f.management.publishes.load(Ordering::SeqCst), 1);
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 0);
    assert!(card.expires_at > f.base.event.expires_at);
}
#[tokio::test]
async fn concurrent_create_and_publish_attempts_are_fenced() {
    let f = Fixture::new(false).await;
    let card = f.prepare().await;
    let id = &card.native_whatsapp_flow.as_ref().unwrap().asset_registry;
    let _ = tokio::join!(
        f.forms.provisioner.advance(id),
        f.forms.provisioner.advance(id)
    );
    for _ in 0..5 {
        let _ = tokio::join!(
            f.forms.provisioner.advance(id),
            f.forms.provisioner.advance(id)
        );
    }
    assert_eq!(f.management.creates.load(Ordering::SeqCst), 1);
    assert_eq!(f.management.publishes.load(Ordering::SeqCst), 1);
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 0);
}
#[tokio::test]
async fn unknown_create_and_publish_reconcile_without_repeating_mutations() {
    let f = Fixture::new(false).await;
    f.management.unknown_create.store(true, Ordering::SeqCst);
    f.management.unknown_publish.store(true, Ordering::SeqCst);
    let card = f.prepare().await;
    let id = &card.native_whatsapp_flow.as_ref().unwrap().asset_registry;
    f.forms.provisioner.advance(id).await.unwrap();
    f.management.ambiguous.store(true, Ordering::SeqCst);
    f.forms.provisioner.advance(id).await.unwrap();
    assert!(matches!(
        f.forms
            .status(&f.base.channel, &f.base.event)
            .await
            .unwrap()
            .state,
        FormPreparationState::Uncertain { .. }
    ));
    f.management.ambiguous.store(false, Ordering::SeqCst);
    for _ in 0..6 {
        f.forms.provisioner.advance(id).await.unwrap();
    }
    assert!(matches!(
        f.forms
            .status(&f.base.channel, &f.base.event)
            .await
            .unwrap()
            .state,
        FormPreparationState::Ready { .. }
    ));
    assert_eq!(f.management.creates.load(Ordering::SeqCst), 1);
    assert_eq!(f.management.publishes.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn explicit_commit_is_one_send_across_retries_and_other_keys() {
    let f = Fixture::new(true).await;
    let card = f.ready().await;
    let (left, right) = tokio::join!(f.commit(&card, "commit"), f.commit(&card, "commit"));
    assert!(left.is_ok() || right.is_ok());
    let receipt = f.commit(&card, "commit").await.unwrap();
    assert!(matches!(
        receipt.delivery,
        DeliveryOutcome::Confirmed { .. }
    ));
    assert!(receipt.message_ref.is_some());
    assert_eq!(
        f.commit(&card, "new-key").await.unwrap_err(),
        Error::Conflict
    );
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn unknown_send_remains_fenced_and_does_not_issue_a_reference() {
    let f = Fixture::new(false).await;
    let card = f.ready().await;
    f.graph.unknown.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        let receipt = f.commit(&card, "commit").await.unwrap();
        assert!(matches!(receipt.delivery, DeliveryOutcome::Unknown { .. }));
        assert!(receipt.message_ref.is_none());
    }
    assert_eq!(
        f.commit(&card, "new-key").await.unwrap_err(),
        Error::Conflict
    );
    assert_eq!(f.graph.calls.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn callbacks_bind_sender_wamid_source_schema_and_one_durable_winner() {
    let f = Fixture::new(true).await;
    let card = f.ready().await;
    f.commit(&card, "commit").await.unwrap();
    let callback = f.callback(&card);
    for index in 0..6 {
        let mut bad = callback.clone();
        match index{0=>bad.sender="9999".into(),1=>bad.context="wamid.other".into(),2=>bad.revision=2,3=>bad.fields.insert("f4".into(),json!("bad")).map(|_|()).unwrap_or(()),4=>bad.timestamp=1,_=>bad.source=serde_json::from_value(json!({"type":"whatsapp","app_id":"99999","waba_id":"67890","phone_number_id":"11111"})).unwrap()};
        assert!(f
            .base
            .store
            .consume_whatsapp_flow(&f.base.channel, &bad)
            .await
            .is_err());
    }
    let id = f
        .base
        .store
        .consume_whatsapp_flow(&f.base.channel, &callback)
        .await
        .unwrap();
    assert_eq!(id, card.id);
    assert_eq!(
        f.base
            .store
            .consume_whatsapp_flow(&f.base.channel, &callback)
            .await
            .unwrap(),
        id
    );
    let mut different = callback.clone();
    different.id = "wamid.other-completion".into();
    assert!(f
        .base
        .store
        .consume_whatsapp_flow(&f.base.channel, &different)
        .await
        .is_err());
    let pending = f
        .base
        .store
        .whatsapp_flow_pending(&id, &f.base.channel)
        .await
        .unwrap();
    assert!(!pending.admitted);
    assert!(!serde_json::to_string(&pending)
        .unwrap()
        .contains("flow_token"));
    let page = f
        .base
        .store
        .whatsapp_flow_recovery_page(None)
        .await
        .unwrap();
    assert!(page.cards.iter().any(|(id, _)| id == &card.id));
    crate::interactions::whatsapp_flow::current_dispatch(
        &f.base.server.records,
        &std::sync::Arc::new(crate::ingress::routing_plan::fixture::keys()),
        &f.base.channel,
        &pending.activity,
        &pending.event,
    )
    .await
    .unwrap();
    f.base.store.whatsapp_flow_admitted(&id).await.unwrap();
    assert!(
        f.base
            .store
            .whatsapp_flow_pending(&id, &f.base.channel)
            .await
            .unwrap()
            .admitted
    );
}
