#[tokio::test]
async fn discord_modal_attempt_expiry_denies_fresh_submit_but_preserves_exact_consumed_recovery() {
    use crate::discord::{
        components_fixture::FixtureState,
        modal_fixture::{card, launch, restored, submit},
    };
    for consumed in [false, true] {
        let f = FixtureState::new().await;
        let card = card(&f).await;
        let (_, custom) = launch(&f, &card, 2).await;
        let raw = submit(&f, &custom);
        if consumed {
            f.setup.fixture.fail(&f.id(&raw), false);
            assert!(f.receive(raw.clone(), 3).await.is_err());
        }
        let (mut saved, version) = f.store.load(&card.card.id).await.unwrap();
        saved.discord_form_launch.as_mut().unwrap().expires_at = super::card::now() - 1;
        f.store.save(&saved, Some(version)).await.unwrap();
        f.receive(raw.clone(), 4).await.unwrap();
        assert_eq!(
            f.store
                .load(&card.card.id)
                .await
                .unwrap()
                .0
                .consumed
                .is_some(),
            consumed
        );
        if consumed {
            assert_eq!(
                restored(&f, &raw).await.request.conversation_id,
                f.original.conversation_id
            );
        } else {
            assert!(!f
                .setup
                .fixture
                .memory
                .rows
                .lock()
                .unwrap()
                .contains_key(&f.id(&raw)));
        }
    }
}
