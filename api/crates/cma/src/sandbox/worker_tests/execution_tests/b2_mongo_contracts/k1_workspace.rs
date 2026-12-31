use super::*;
use crate::sandbox::worker_tests::native_pool_tests::NATIVE_POOL_FIXTURE_IMAGE;

pub(in crate::sandbox::worker_tests) async fn active_workspace_policy_fixture(
) -> (MongoSandboxStore, mongodb::Database, Harness, Sandbox) {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;

    let (store, database) = create_store().await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let issuer = RoutedCredentialProvider::new(custody.clone()).await;
    let at = layer2_core::now_rfc3339();
    let ctx = admit(&store, harness.create().await, &at).await;
    assert_eq!(
        store
            .core()
            .begin_cold_create_allocation(&ctx)
            .await
            .unwrap(),
        cma_core_store::guarded::TransitionOutcome::Applied,
    );
    let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let home = fixture_home(&ctx.sandbox_id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let revision = parent.revision;
    parent.revision += 1;
    assert_eq!(
        store
            .core()
            .save_cold_create_progress(
                &ctx,
                revision,
                &parent,
                crate::store::sandbox_replacement_fields
            )
            .await
            .unwrap(),
        cma_core_store::guarded::TransitionOutcome::Applied,
    );
    let adapter = Arc::new(
        CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
            .with_home_volumes(Arc::new(InstallationHome(attachment))),
    );
    let worker = harness.worker_with_runtime_image(
        &ctx.lease.owner_member,
        adapter,
        NATIVE_POOL_FIXTURE_IMAGE,
    );
    let receipt = worker
        .execute_cold_create_in_fixture_scope(&store, Some(&issuer.controller), &custody, &ctx)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_cold_create(&ctx, &custody, receipt, &at)
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let active = store.get_sandbox(&ctx.sandbox_id).await.unwrap().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    (store, database, harness, active)
}
