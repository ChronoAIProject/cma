use super::*;
use crate::config::UsageCaptureConfig;
use crate::store::sandbox_usage_export::{schema, CAPTURES};
use layer2_core::sandbox::{RuntimeBinding, SandboxHome, TypedFailure};
use layer3_adapter::{HomeVolumePolicy, HomeVolumeReceipt};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const LIVE: usize = 8;
const RETAINED: usize = 4;
const CURRENT: usize = LIVE + RETAINED;
const HISTORY: usize = 512;

#[derive(Default)]
struct Commands {
    parent_updates: AtomicUsize,
    captures: AtomicUsize,
    conflicts: AtomicUsize,
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sandbox_usage_checkpoint_scans_and_writes_scale_with_due_sandboxes() {
    for replicas in [2, 10] {
        measure(replicas).await;
    }
}

async fn measure(replicas: usize) {
    let commands = Arc::new(Commands::default());
    let observed = commands.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.max_pool_size = Some(4);
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event) => {
            if event.command.get_str("update").ok() == Some("sandboxes") {
                observed.parent_updates.fetch_add(1, Ordering::Relaxed);
            }
            if event.command.get_str("insert").ok() == Some(CAPTURES) {
                observed.captures.fetch_add(1, Ordering::Relaxed);
            }
        }
        CommandEvent::Failed(event) => {
            if matches!(event.failure.kind.as_ref(), mongodb::error::ErrorKind::Command(error) if error.code == 112)
            {
                observed.conflicts.fetch_add(1, Ordering::Relaxed);
            }
        }
        _ => {}
    }));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&format!(
        "cma_usage_checkpoint_scale_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let store = MongoSandboxStore::open(&client, database.name())
        .await
        .unwrap();
    checkpoint_schema::declare(&database).await.unwrap();
    for _ in 0..schema::MAX_STEPS {
        if !schema::apply_next(&database).await.unwrap() {
            break;
        }
    }
    let store = store
        .with_usage_capture(Some(UsageCaptureConfig {
            namespace: "fixture-checkpoint-scale".into(),
            owner_issuer: "https://issuer.example.invalid".into(),
            completeness_enabled: false,
            live_checkpoint_seconds: 120,
        }))
        .await
        .unwrap();

    for n in 0..CURRENT {
        let parent = parent(n);
        store.create_sandbox(parent.clone()).await.unwrap();
        store
            .append_sandbox_event(
                &parent.id,
                parent.created_at.clone(),
                SandboxEventKind::Created,
            )
            .await
            .unwrap();
        // Seed per-Sandbox leases before measuring steady-state contention.
        CheckpointLease::claim(&store, parent.id.as_str(), "seed", 300)
            .await
            .unwrap()
            .unwrap();
    }
    let expired = DateTime::from_millis(0);
    checkpoint_lease::collection(&store)
        .update_many(doc! {}, doc! {"$set":{"lease_until":expired}})
        .await
        .unwrap();
    store
        .sandboxes
        .insert_many((0..HISTORY).map(|n| {
            doc! {
                "_id":format!("historical-{n:04}"),"status":"retired","owner":"fixture",
                "retired_at":"2026-09-05T00:00:00Z",
            }
        }))
        .await
        .unwrap();

    commands.parent_updates.store(0, Ordering::Relaxed);
    commands.captures.store(0, Ordering::Relaxed);
    commands.conflicts.store(0, Ordering::Relaxed);
    let start = std::time::Instant::now();
    sweep(&store, replicas).await;
    let parent_updates = commands.parent_updates.load(Ordering::Relaxed);
    let captures = commands.captures.load(Ordering::Relaxed);
    let conflicts = commands.conflicts.load(Ordering::Relaxed);
    eprintln!("checkpoint replicas={replicas} live={LIVE} retained={RETAINED} history={HISTORY} parent_updates={parent_updates} capture_inserts={captures} write_conflicts={conflicts} elapsed_ms={}", start.elapsed().as_millis());
    // One usage guard and one existing capture-source fence per due Sandbox.
    assert_eq!(parent_updates, CURRENT * 2);
    assert_eq!(captures, CURRENT);
    assert_eq!(conflicts, 0);
    assert_eq!(
        store
            .sandbox_usage_events
            .count_documents(doc! {})
            .await
            .unwrap(),
        (CURRENT * 2) as u64
    );
    assert_eq!(
        checkpoint_lease::collection(&store)
            .count_documents(doc! {})
            .await
            .unwrap(),
        CURRENT as u64
    );

    // All replicas must observe the shared persisted deadline on an immediate
    // subsequent sweep, even when no process-local timer state is retained.
    sweep(&store, replicas).await;
    assert_eq!(
        commands.parent_updates.load(Ordering::Relaxed),
        parent_updates
    );
    assert_eq!(commands.captures.load(Ordering::Relaxed), captures);
    database.drop().await.unwrap();
}

async fn sweep(store: &MongoSandboxStore, replicas: usize) {
    for result in futures_util::future::join_all((0..replicas).map(|n| async move {
        let holder = format!("fixture-member-{n}");
        store.checkpoint_usage(LIVE_STATUSES, 120, &holder).await?;
        store
            .checkpoint_usage(RETAINED_STATUSES, 300, &holder)
            .await
    }))
    .await
    {
        result.unwrap();
    }
}

fn parent(n: usize) -> Sandbox {
    let mut parent =
        crate::store::sandbox_mongo_integration_tests::sandbox(&format!("checkpoint-scale-{n:02}"));
    parent.name = format!("fixture-{n:02}");
    if n < LIVE {
        parent.runtime = Some(RuntimeBinding {
            runtime_id: format!("fixture-runtime-{n:02}"),
            runtime_version: "fixture-image".into(),
            bound_at: parent.created_at.clone(),
            boot_id: None,
            provision_generation: None,
        });
    } else {
        parent.status = SandboxStatus::Failed;
        parent.failure = Some(TypedFailure {
            class: "fixture-runtime-failure".into(),
            detail: "fixture".into(),
        });
        parent.credential.delivered = false;
        parent.credential.current = None;
        let mut home = SandboxHome::reserve(
            &parent.id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "fixture-home".into(),
                capacity_gib: 10,
                template_name: "fixture-seed".into(),
                template_generation: "fixture-generation".into(),
            },
        )
        .unwrap();
        home.bind(HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: format!("fixture-volume-{n:02}"),
            storage_generation: format!("fixture-storage-generation-{n:02}"),
        })
        .unwrap();
        parent.lifecycle.home = Some(Box::new(home));
    }
    parent
}
