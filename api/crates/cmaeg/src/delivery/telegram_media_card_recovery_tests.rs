use super::*;
use crate::{ingress::routing_store::test_server::Fault, interactions::InteractionStore};
use std::time::Duration;

#[tokio::test]
async fn telegram_media_card_edits_exact_retry_survives_restart_and_competing_requests() {
    let (mut f, original) = ready(false, NativeMediaKind::File).await;
    let requested = update_message("One edit");
    let (first, second) = tokio::join!(
        update(&f, &original, &requested),
        update(&f, &original, &requested)
    );
    assert!(
        matches!(first.delivery, DeliveryOutcome::Confirmed { .. })
            || matches!(second.delivery, DeliveryOutcome::Confirmed { .. })
    );
    assert_eq!(f.platform.calls().len(), 2);
    let store = Arc::new(InteractionStore::new(
        f.records.records.clone(),
        Arc::new(fixture::keys()),
        f.provider.client(true, Duration::from_secs(2)),
    ));
    f.sender.relay = f.sender.relay.with_interactions(store.clone());
    f.store = store;
    let replay = confirmed(update(&f, &original, &requested).await);
    assert_eq!(replay.platform_message_id, "800");
    assert_eq!(f.platform.calls().len(), 2);
    assert!(matches!(
        update(&f, &original, &update_message("Different edit"))
            .await
            .delivery,
        DeliveryOutcome::Rejected { .. }
    ));
    assert_eq!(f.platform.calls().len(), 2);
}

#[tokio::test]
async fn telegram_media_card_edits_lost_platform_response_never_retries_or_revives_buttons() {
    let (f, original) = ready(false, NativeMediaKind::File).await;
    let locator = f.locator();
    let mut answer = Answer::ok();
    answer.broken = true;
    f.platform.answer(answer);
    for _ in 0..2 {
        assert!(matches!(
            update(&f, &original, &update_message("Maybe edited"))
                .await
                .delivery,
            DeliveryOutcome::Unknown { .. }
        ));
    }
    assert_eq!(f.platform.calls().len(), 2);
    assert!(matches!(
        f.store
            .consume_for_dispatch(
                &f.channel,
                &f.activity,
                "telegram:77:-42",
                "click",
                &locator,
                "800",
                None
            )
            .await,
        Err(Error::Denied)
    ));
}

#[tokio::test]
async fn telegram_media_card_edits_lost_final_receipt_recovers_bound_successor_and_unlocks() {
    for committed in [false, true] {
        let (f, original) = ready(false, NativeMediaKind::File).await;
        let memory = f.records.memory.clone();
        let id = original.interaction_record_id.clone().unwrap();
        *f.platform.memory.on_send.lock().unwrap() = Some(Arc::new(move |_| {
            *memory.fault.lock().unwrap() = Some(Fault {
                id: id.clone(),
                store: committed,
                lose_read: false,
                skip: 0,
            });
        }));
        let first = update(&f, &original, &update_message("Recovered")).await;
        if committed {
            assert!(matches!(first.delivery, DeliveryOutcome::Confirmed { .. }));
        } else {
            assert!(matches!(first.delivery, DeliveryOutcome::Unknown { .. }));
        }
        *f.platform.memory.on_send.lock().unwrap() = None;
        let revised = confirmed(update(&f, &original, &update_message("Recovered")).await);
        assert_eq!(f.platform.calls().len(), 2);
        confirmed(update(&f, &revised, &update_message("Next edit")).await);
        assert_eq!(f.platform.calls().len(), 3);
    }
}

#[tokio::test]
async fn telegram_media_card_edits_lost_binding_response_and_read_recovers_without_resend() {
    let (f, original) = ready(false, NativeMediaKind::File).await;
    let memory = f.records.memory.clone();
    *f.platform.memory.on_send.lock().unwrap() = Some(Arc::new(move |request| {
        let body: Value = serde_json::from_slice(&request.body).unwrap();
        let locator = body["reply_markup"]["inline_keyboard"][0][0]["callback_data"]
            .as_str()
            .unwrap();
        let id = uuid::Uuid::parse_str(locator.split(':').nth(1).unwrap())
            .unwrap()
            .to_string();
        *memory.fault.lock().unwrap() = Some(Fault {
            id,
            store: true,
            lose_read: true,
            skip: 0,
        });
    }));
    let request = update_message("Bound but read lost");
    assert!(matches!(
        update(&f, &original, &request).await.delivery,
        DeliveryOutcome::Unknown { .. }
    ));
    *f.platform.memory.on_send.lock().unwrap() = None;
    let successor = confirmed(update(&f, &original, &request).await);
    assert_eq!(f.platform.calls().len(), 2);
    confirmed(update(&f, &successor, &update_message("Continue")).await);
    assert_eq!(f.platform.calls().len(), 3);
}

#[tokio::test]
async fn telegram_media_card_edit_replay_cannot_release_a_later_mutation_lock() {
    let (f, original) = ready(false, NativeMediaKind::File).await;
    let requested = update_message("First");
    let revised = confirmed(update(&f, &original, &requested).await);
    let serial = f.store.telegram_media_mutations();
    let destination = crate::tools::message_effects::mutation::destination("77", "-42", "800");
    let held = serial
        .acquire(
            destination,
            &f.channel.definition.owner.subject,
            f.event.expires_at,
        )
        .await
        .unwrap()
        .unwrap();
    confirmed(update(&f, &original, &requested).await);
    assert!(matches!(
        update(&f, &revised, &update_message("Second"))
            .await
            .delivery,
        DeliveryOutcome::Unknown { .. }
    ));
    assert_eq!(f.platform.calls().len(), 2);
    serial.release(held).await.unwrap();
    confirmed(update(&f, &revised, &update_message("Second")).await);
    assert_eq!(f.platform.calls().len(), 3);
}
