use super::*;
use layer2_core::agent_ownership::OwnershipStore;
use tokio::sync::Barrier;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn concurrent_agent_starts_share_member_permit_with_heartbeat() {
    const STARTS: usize = 6;
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let fixture = Arc::new(ScopedDeleteFixture::with_member_write_admission(client).await);
    let mut agents = Vec::new();
    for index in 0..STARTS {
        agents.push(
            fixture
                .harness
                .admit(&format!("concurrent-start-{index}"), Vec::new())
                .await,
        );
    }
    let candidates =
        futures_util::future::join_all(agents.iter().map(|agent| fixture.candidate(&agent.id)))
            .await;
    let rendezvous = Arc::new(Barrier::new(STARTS + 1));
    let starts = candidates.into_iter().map(|candidate| {
        let fixture = fixture.clone();
        let rendezvous = rendezvous.clone();
        tokio::spawn(async move {
            rendezvous.wait().await;
            assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
            let agent = fixture.harness.stored(&candidate.id).await;
            assert_eq!(agent.status, AgentStatus::Ready);
            assert!(agent.conversation.conversation_id.is_some());
        })
    });
    let ownership = fixture.harness.store.agent_ownership.as_ref().unwrap();
    let member = fixture.harness.store.agent_manager_instance().unwrap();
    let heartbeat = async {
        rendezvous.wait().await;
        let membership = ownership.heartbeat(member, false).await.unwrap();
        assert!(membership
            .members
            .iter()
            .any(|row| row.instance_id == member
                && !row.draining
                && row.is_live(membership.now_ms)));
    };
    let (started, ()) = tokio::join!(futures_util::future::join_all(starts), heartbeat);
    for result in started {
        result.unwrap();
    }
    assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), STARTS);
    fixture.database.drop().await.unwrap();
}
