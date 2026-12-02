use super::*;
use crate::sandbox::runtime_attachment::adopt_bound_runtime;
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::{SandboxCustomRuntimeMigration, SandboxCustomRuntimeOrigin};

fn image(letter: char) -> String {
    format!(
        "registry.example/runtime@sha256:{}",
        letter.to_string().repeat(64)
    )
}

async fn active(store: &MongoSandboxStore) -> (fixture::NativeFixture, Sandbox, SystemTime) {
    let mut active = MongoSandboxStore::retained_pause_fixture_sandbox();
    active.profile.content.runtime_image = Some(image('a'));
    active.profile.digest = layer2_core::profiles::content_digest(&active.profile.content).unwrap();
    let native = fixture::NativeFixture::new(&mut active).await;
    store.create_sandbox(active.clone()).await.unwrap();
    let active = store.get_sandbox(&active.id).await.unwrap().unwrap();
    let now = SystemTime::now();
    // Consume the provider fixture's intentional first Status stall. The next
    // production adoption still has to verify the original provider and Home.
    {
        let adoption = adopt_bound_runtime(native.adapter.as_ref(), &active, "test");
        tokio::pin!(adoption);
        tokio::select! {
            () = native.transport.entered.notified() => {}
            result = &mut adoption => panic!("expected the initial Status to stall: {result:?}"),
        }
    }
    assert_eq!(active.runtime.as_ref().unwrap().runtime_version, image('a'));
    (native, active, now)
}

fn request(sandbox: &Sandbox, target: char) -> SandboxCustomRuntimeMigration {
    SandboxCustomRuntimeMigration {
        request_key: format!("custom-runtime-{target}"),
        expected_revision: sandbox.revision,
        expected_image: sandbox.effective_custom_runtime_image().unwrap().into(),
        target_image: image(target),
        origin: SandboxCustomRuntimeOrigin::capture(sandbox).unwrap(),
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custom_runtime_queued_target_preserves_exact_source_adoption() {
    let (client, name, store) = database().await;
    let (native, active, now) = active(&store).await;
    let mut queued = active.clone();
    queued
        .request_custom_runtime_migration(request(&active, 'b'), &image('b'), rfc3339_at(now))
        .unwrap();
    assert_eq!(
        sandbox_spec(&queued, "test").unwrap().runtime_image,
        Some(image('a'))
    );
    assert_eq!(queued.profile, active.profile);
    let source = crate::sandbox::runtime_attachment::retained_runtime_request(
        &queued,
        active.runtime.as_ref().unwrap(),
        "test",
    )
    .unwrap();
    assert_eq!(source.expected_image, Some(image('a')));
    assert_eq!(source.spec.runtime_image, Some(image('a')));
    let before = native.api.state.lock().unwrap().calls.len();
    let handle = adopt_bound_runtime(native.adapter.as_ref(), &queued, "test")
        .await
        .unwrap();
    assert_eq!(handle, source.handle);
    assert_eq!(native.transport.responses.load(Ordering::SeqCst), 1);
    {
        let state = native.api.state.lock().unwrap();
        let calls = &state.calls[before..];
        assert!(!calls.is_empty());
        assert!(calls.iter().all(|(method, _)| method == "GET"));
    }
    // The proposal is still local: admission must use the dedicated store path.
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custom_runtime_invalid_authority_fails_before_provider_inspection() {
    let (client, name, store) = database().await;
    let (native, active, now) = active(&store).await;
    let handle = adopt_bound_runtime(native.adapter.as_ref(), &active, "test")
        .await
        .unwrap();
    assert_eq!(handle.0, active.runtime.as_ref().unwrap().runtime_id);
    let mut queued = active.clone();
    queued
        .request_custom_runtime_migration(request(&active, 'b'), &image('b'), rfc3339_at(now))
        .unwrap();
    queued
        .lifecycle
        .custom_runtime
        .as_mut()
        .unwrap()
        .effective_image = image('d');
    let before = native.api.state.lock().unwrap().calls.clone();
    assert_eq!(native.transport.responses.load(Ordering::SeqCst), 1);
    assert!(sandbox_spec(&queued, "test").is_err());
    assert!(
        adopt_bound_runtime(native.adapter.as_ref(), &queued, "test")
            .await
            .is_err()
    );
    assert_eq!(native.api.state.lock().unwrap().calls, before);
    assert_eq!(native.transport.responses.load(Ordering::SeqCst), 1);
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(active));
    client.database(&name).drop().await.unwrap();
}

#[path = "custom_runtime_lifecycle_tests.rs"]
mod lifecycle;
