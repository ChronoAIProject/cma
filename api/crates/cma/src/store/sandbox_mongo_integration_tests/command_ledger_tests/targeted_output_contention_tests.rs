use super::*;
use crate::store::agent_conversation_store::partial_checkpoint;
use std::time::Duration;
use tokio::sync::Notify;

async fn control_during_output(paired: bool) {
    let (client, name) = database("control_output_retry").await;
    let (other, agent, request, _) = composed(&name, &client).await;
    let checkpoint = partial_checkpoint(&agent, "working");
    let writes = Arc::new(Mutex::new(Vec::new()));
    let observed = writes.clone();
    let ready = Arc::new(Notify::new());
    let hold = ready.clone();
    let (release, wait) = std::sync::mpsc::channel();
    let wait = Mutex::new(wait);
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        let command = &event.command;
        if command.get_str("update").ok() == Some("agents")
            && command.get_str("comment").ok() == Some("lifecycle.side_write")
        {
            let first = {
                let mut writes = observed.lock().unwrap();
                writes.push("checkpoint");
                writes.len() == 1
            };
            if first {
                // Pause before sending the first write, after the checkpoint read its snapshot.
                hold.notify_one();
                tokio::task::block_in_place(|| {
                    wait.lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(8))
                        .unwrap()
                });
            }
        } else if command.get_str("update").ok() == Some("agent_commands")
            || command.get_array("ops").is_ok_and(|ops| {
                ops.iter().filter_map(|op| op.as_document()).any(|op| {
                    op.get_document("updateMods")
                        .and_then(|update| update.get_document("$inc"))
                        .is_ok_and(|fields| fields.contains_key("explicit_control_admission_fence"))
                })
            })
        {
            let mut writes = observed.lock().unwrap();
            if !writes.contains(&"control") {
                writes.push("control");
            }
        }
    }));
    let store = Arc::new(
        MongoSandboxStore::open(&Client::with_options(options).unwrap(), &name)
            .await
            .unwrap()
            .with_agent_control_write_coordination(true),
    );
    let post =
        Arc::new(super::public::ControlPost::new(&store, &agent, &request.target, paired).await);
    let output = tokio::spawn({
        let store = store.clone();
        let agent = agent.clone();
        let checkpoint = checkpoint.clone();
        async move {
            store
                .commit_agent_message_update(agent, None, checkpoint, None)
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(4), ready.notified())
        .await
        .unwrap();
    // A real append on a different replica changes the Agent fence, causing Mongo to
    // abort the checkpoint without changing the active turn or public revision.
    let parent = other.get_sandbox(&agent.sandbox_id).await.unwrap().unwrap();
    let queued = super::super::work_tests::live_request(&agent, &parent, "queued-first");
    let queued = record(other.reserve_command(queued).await.unwrap());
    assert_eq!(queued.receipt.agent_order, 2);
    let started = tokio::time::Instant::now();
    let control = tokio::spawn({
        let post = post.clone();
        async move { post.send().await }
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !store.agent_writes.has_waiting_writer(&agent.id) {
            assert!(!control.is_finished());
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    release.send(()).unwrap();
    let (status, _, accepted) = control.await.unwrap();
    let elapsed = started.elapsed();
    assert_eq!(status, axum::http::StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(output.await.unwrap().unwrap(), checkpoint.outcome);
    assert_eq!(
        store.agent_message_checkpoint(&agent.id).await.unwrap(),
        Some(checkpoint)
    );
    let observed = writes.lock().unwrap().clone();
    println!(
        "paired={paired} control_elapsed_ms={} writes={observed:?}",
        elapsed.as_millis()
    );
    assert_eq!(observed, ["checkpoint", "control", "checkpoint"]);
    let (status, _, replay) = post.send().await;
    assert_eq!(status, axum::http::StatusCode::ACCEPTED);
    assert_eq!(replay, accepted);
    let admitted = if paired { 2 } else { 1 };
    assert_eq!(
        store.agent_commands.count_documents(doc! {}).await.unwrap(),
        2 + admitted
    );
    assert_eq!(
        store
            .command_authorization_audits
            .count_documents(doc! {})
            .await
            .unwrap(),
        admitted
    );
    assert_eq!(
        store
            .get_command(&queued.receipt.envelope.command_id)
            .await
            .unwrap(),
        Some(queued)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_stop_precedes_contended_output_retry() {
    control_during_output(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_pair_precedes_contended_output_retry() {
    control_during_output(true).await;
}
