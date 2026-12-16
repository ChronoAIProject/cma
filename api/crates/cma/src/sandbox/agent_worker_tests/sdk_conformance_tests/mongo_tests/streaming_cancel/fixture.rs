use super::*;
use crate::sandbox::agent_worker_tests::first_message_contention_tests::scoped_startup::Fixture;

pub(super) async fn with_mongo(scenario: Scenario) {
    let key = if matches!(scenario, Scenario::Replacement(Cutoff::LostAck)) {
        "CHRONO_TEST_MONGODB_FAILPOINT_URI"
    } else {
        "CHRONO_TEST_MONGODB_URI"
    };
    let uri = std::env::var(key).expect("test Mongo replica URI");
    let name = format!("cma_stream_cancel_{}", AgentId::generate());
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    options.default_database = Some(name);
    let client = Client::with_options(options).unwrap();
    let fixture = Fixture::new(client.clone()).await;
    let database = fixture.database.clone();
    let result = std::panic::AssertUnwindSafe(async {
        let admitted = fixture.admit("streaming-response-cancel", None).await;
        fixture.run_startup(&admitted.id).await;
        let agent = fixture.stored(&admitted.id).await;
        assert_eq!(agent.status, AgentStatus::Ready);
        let authority = fixture.authority(&agent).await;
        let coordinator = fixture.coordinator;
        let run = authority.run(exercise(
            fixture.harness,
            &client,
            database.name(),
            agent,
            scenario,
            coordinator.clone(),
        ));
        tokio::pin!(run);
        if matches!(scenario, Scenario::ControlPickup { .. }) {
            let mut heartbeat = tokio::time::interval(Duration::from_millis(500));
            loop {
                tokio::select! {
                    result = &mut run => break result.unwrap(),
                    _ = heartbeat.tick() => {
                        assert!(coordinator.maintain().await.unwrap().is_empty());
                    }
                }
            }
        } else {
            run.await.unwrap();
        }
    })
    .catch_unwind()
    .await;
    database.drop().await.unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}
