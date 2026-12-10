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

#[path = "custom_runtime_adoption_contracts.rs"]
mod custom_runtime_adoption_contracts;

#[path = "custom_runtime_lifecycle_tests.rs"]
mod lifecycle;
