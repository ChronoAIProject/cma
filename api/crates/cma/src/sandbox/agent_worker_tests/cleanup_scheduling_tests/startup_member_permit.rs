use super::*;
use layer2_core::agent_ownership::OwnershipStore;
use mongodb::options::ClientOptions;
use tokio::sync::Barrier;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn concurrent_agent_starts_share_member_permit_with_heartbeat() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    exercise_concurrent_starts(client, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn concurrent_agent_starts_reach_ready_after_member_write_conflicts() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let app = format!("startup-member-{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app.clone());
    exercise_concurrent_starts(Client::with_options(options).unwrap(), Some(&app)).await;
}

async fn exercise_concurrent_starts(client: Client, inject_for: Option<&str>) {
    const STARTS: usize = 6;
    const INJECTED_CONFLICTS: i32 = 6;
    let admin = client.database("admin");
    let fixture = Arc::new(ScopedDeleteFixture::with_member_write_admission(client.clone()).await);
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
    let armed = if let Some(app) = inject_for {
        // Isolate StartAgent's fence writes from the ownership acquisition
        // that also updates the member row.
        for candidate in &candidates {
            assert!(fixture
                .coordinator
                .acquire(&candidate.id)
                .await
                .unwrap()
                .is_some());
        }
        Some(admin.run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": INJECTED_CONFLICTS},
            "data": {"appName": app,
                "namespace": format!("{}.cma_agent_manager_members", fixture.database.name()),
                "failCommands": ["update"], "errorCode": 112_i32,
                "errorLabels": ["TransientTransactionError"]},
        }).await.unwrap())
    } else {
        None
    };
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
        // The faulted run targets StartAgent updates on this client. The
        // other run exercises a heartbeat contending for the same permit.
        if inject_for.is_some() {
            return;
        }
        let membership = ownership.heartbeat(member, false).await.unwrap();
        assert!(membership
            .members
            .iter()
            .any(|row| row.instance_id == member
                && !row.draining
                && row.is_live(membership.now_ms)));
    };
    let (started, ()) = tokio::join!(futures_util::future::join_all(starts), heartbeat);
    if let Some(armed) = armed {
        let disarmed = admin
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": "off",
            })
            .await
            .unwrap();
        let count = |reply: &Document| {
            reply
                .get_i64("count")
                .or_else(|_| reply.get_i32("count").map(i64::from))
                .unwrap()
        };
        assert_eq!(
            count(&disarmed) - count(&armed),
            i64::from(INJECTED_CONFLICTS)
        );
    }
    for result in started {
        result.unwrap();
    }
    assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), STARTS);
    fixture.database.drop().await.unwrap();
    drop(fixture);
    client.shutdown().await;
}
