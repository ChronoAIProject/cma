use super::BotWorker;
use layer2_core::bots::{test_support as tests, *};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};
#[allow(
    dead_code,
    reason = "The external boundary cases use the full recording fixture"
)]
#[path = "../../tests/bot_worker/fixture.rs"]
mod fixture;
use fixture::Fixture;

#[tokio::test]
async fn interrupted_creator_uses_reserved_channel_identity_and_never_remints() {
    let f = Fixture::new().await;
    let mut bot = f
        .service
        .claim(&f.bot_id, "lost", SystemTime::now())
        .await
        .unwrap()
        .unwrap();
    let lost = BotWorker::new(f.service.clone(), f.provider.clone(), "lost".into());
    let secrets = lost.mint_pair(&mut bot, false).await.unwrap();
    // The remote create commits; its local response/checkpoint is lost.
    f.provider.create_channel(&bot, &secrets).await.unwrap();
    f.ready().await;
    f.worker.run(&f.bot_id).await.unwrap();
    let bot = f.bot().await;
    assert_eq!(
        bot.state,
        BotState::Failed {
            reason: "interrupted_creation".into()
        }
    );
    assert!(bot.work.is_none());
    assert!(f.provider.0.lock().unwrap().keys.is_empty());
}

#[tokio::test]
async fn failed_completion_cannot_abandon_recorded_resources() {
    let f = Fixture::new().await;
    let mut bot = f
        .service
        .claim(&f.bot_id, "worker", SystemTime::now())
        .await
        .unwrap()
        .unwrap();
    f.worker.mint_pair(&mut bot, false).await.unwrap();
    assert_eq!(
        f.service
            .complete(
                &mut bot,
                "worker",
                BotState::Failed {
                    reason: "failed".into()
                }
            )
            .await,
        Err(BotError::Conflict)
    );
    assert!(f.bot().await.work.is_some());
}
