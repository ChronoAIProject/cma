use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn default_preparation_accepts_every_agent_without_a_cohort() {
    let preparation = Preparation::default();
    let completed = AtomicUsize::new(0);
    for index in 0..1_000 {
        preparation
            .prepare(&AgentId(format!("agt_fleet_{index}")), async {
                completed.fetch_add(1, Ordering::SeqCst);
                Ok(Prepared::Audited)
            })
            .await;
    }
    assert_eq!(completed.load(Ordering::SeqCst), 1_000);
}

#[tokio::test]
async fn busy_preparation_never_polls_work() {
    let id = AgentId("agt_prepare".into());
    let preparation = Preparation::default();
    let permit = preparation.slots.acquire().await.unwrap();
    for index in 0..171 {
        preparation
            .prepare(&AgentId(format!("agt_{index}")), async {
                panic!("busy preparation")
            })
            .await;
    }
    assert!(preparation.cooldowns.lock().unwrap().is_empty());
    drop(permit);
    preparation
        .prepare(&id, async { Ok(Prepared::Audited) })
        .await;
    preparation
        .prepare(&id, async { panic!("duplicate prepared Agent") })
        .await;
}

#[tokio::test]
async fn failure_is_per_agent_and_cooldowns_are_bounded() {
    let preparation = Preparation::default();
    let failed = AgentId("agt_failed".into());
    preparation.prepare(&failed, async { Err(()) }).await;
    preparation
        .prepare(&failed, async { panic!("failed Agent cooldown") })
        .await;
    preparation
        .prepare(&AgentId("agt_healthy".into()), async {
            Ok(Prepared::Reused)
        })
        .await;
    assert_eq!(preparation.slots.available_permits(), 1);
    preparation
        .cooldowns
        .lock()
        .unwrap()
        .insert(failed.clone(), Instant::now());
    preparation
        .prepare(&failed, async { Ok(Prepared::Audited) })
        .await;
    for index in 0..MAX_CACHED_AGENTS + 20 {
        preparation.remember(
            &AgentId(format!("agt_cache_{index}")),
            Instant::now() + SUCCESS_COOLDOWN,
        );
    }
    assert_eq!(
        preparation.cooldowns.lock().unwrap().len(),
        MAX_CACHED_AGENTS
    );
}

#[tokio::test(start_paused = true)]
async fn timed_out_preparation_releases_the_global_slot() {
    let preparation = Preparation::default();
    let started = tokio::time::Instant::now();
    preparation
        .prepare(&AgentId("agt_slow".into()), std::future::pending())
        .await;
    assert_eq!(started.elapsed(), PREPARATION_DEADLINE);
    assert_eq!(preparation.slots.available_permits(), 1);
    preparation
        .prepare(&AgentId("agt_other".into()), async {
            Ok(Prepared::Audited)
        })
        .await;
}

#[tokio::test]
async fn cancellation_and_concurrent_requests_keep_one_preparation() {
    let preparation = Arc::new(Preparation::default());
    let started = Arc::new(tokio::sync::Notify::new());
    let work = Arc::new(AtomicUsize::new(0));
    let task = {
        let preparation = preparation.clone();
        let started = started.clone();
        let work = work.clone();
        tokio::spawn(async move {
            preparation
                .prepare(&AgentId("agt_active".into()), async {
                    work.fetch_add(1, Ordering::SeqCst);
                    started.notify_one();
                    std::future::pending().await
                })
                .await;
        })
    };
    started.notified().await;
    let mut peers = Vec::new();
    for index in 0..20 {
        let preparation = preparation.clone();
        peers.push(tokio::spawn(async move {
            let id = if index % 2 == 0 {
                "agt_active".into()
            } else {
                format!("agt_peer_{index}")
            };
            preparation
                .prepare(&AgentId(id), async { panic!("concurrent preparation") })
                .await;
        }));
    }
    for peer in peers {
        peer.await.unwrap();
    }
    assert_eq!(work.load(Ordering::SeqCst), 1);
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert_eq!(preparation.slots.available_permits(), 1);
    preparation
        .prepare(&AgentId("agt_healthy".into()), async {
            Ok(Prepared::Audited)
        })
        .await;
    preparation
        .prepare(&AgentId("agt_active".into()), async {
            panic!("cancelled Agent cooldown")
        })
        .await;
}
