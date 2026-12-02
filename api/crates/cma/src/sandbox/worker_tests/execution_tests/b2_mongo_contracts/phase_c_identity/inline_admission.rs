use super::*;
use layer1_public::rest::AgentLifecycleProvisioningError;
use layer2_core::profiles::WorkspaceProfileSnapshot;

pub(super) async fn assert_historical_id_refused(
    store: &MongoSandboxStore,
    database: &mongodb::Database,
    ctx: &OperationContext,
    profiles: Arc<MongoProfileStore>,
    parent: &Sandbox,
    reference: &WorkspaceProfileRef,
    profile: WorkspaceProfileSnapshot,
) {
    let mut historical = crate::store::agent_access_fixtures::workspace(parent, "historical");
    historical.id = WorkspaceId::generate();
    assert_ne!(historical.id, ctx.keys().bootstrap_workspace_id(0));
    historical.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    historical.name = profile.content.workspace_name().unwrap();
    historical.path = format!("/home/cma/{}", historical.name);
    historical.profile = profile;
    historical.status = WorkspaceStatus::Preparing;
    historical.resolved_commit = None;
    historical.ready_at = None;
    store.create_workspace(historical.clone()).await.unwrap();
    assert_eq!(
        store.get_workspace(&historical.id).await.unwrap(),
        Some(historical)
    );

    let before = PhaseCSnapshot::read(store, database, ctx).await;
    let result = crate::agent_lifecycle::reserve_phase_c_workspace_for_test(
        Arc::new(store.clone()),
        profiles,
        database,
        parent,
        reference,
        INLINE_ORIGIN,
    )
    .await;

    assert_eq!(PhaseCSnapshot::read(store, database, ctx).await, before);
    assert!(
        matches!(
            &result,
            Err(AgentLifecycleProvisioningError::Conflict(reason))
                if reason == &WorkspaceServiceError::OriginConflict.to_string()
        ),
        "the inline path must refuse the wrong ID before Agent admission: {result:?}"
    );
}
