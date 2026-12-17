use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn standard_runtime_persists_one_final_reply_and_completes_with_incremental_writer() {
    verify_incremental_writer("standard", None).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn shared_desktop_persists_one_final_reply_and_completes_with_incremental_writer() {
    verify_incremental_writer("omarchy", Some(SandboxRuntimeImageOrigin::ManagedMachine)).await;
}

async fn verify_incremental_writer(profile: &str, image_origin: Option<SandboxRuntimeImageOrigin>) {
    let (client, name, _) = database().await;
    segments::schema::migrate(&client.database(&name))
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let image = format!(
        "example.invalid/runtime-{profile}@sha256:{}",
        "a".repeat(64)
    );
    for segmented in [false, true] {
        let id = format!("sbx_incremental_{profile}_{segmented}");
        let current = incremental_working(&store, &id, &image, image_origin, segmented).await;
        let sandbox = store
            .get_sandbox(&current.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sandbox.lifecycle.runtime_image_origin, image_origin);
        let row = store
            .agents
            .find_one(doc! { "_id": current.id.as_str() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(segments::read_format(&row).unwrap().is_some(), segmented);
        record_incremental_terminal(&store, &current).await;

        let current = incremental_working(
            &store,
            &format!("{id}_lifecycle"),
            &image,
            image_origin,
            segmented,
        )
        .await;
        close_without_runtime_terminal(&store, &current).await;
    }
    client.database(&name).drop().await.unwrap();
}
