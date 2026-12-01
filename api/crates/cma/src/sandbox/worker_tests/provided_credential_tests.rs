use super::harness::fenced_mongo::Fixture;
use super::*;
use crate::agent_manager::shard_router::DispatchRouting;
use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::SandboxCredentialAuthority;

pub(super) async fn assert_provided_custody_stays_active(
    fixture: &Fixture,
    worker: &SandboxWorker,
    routing: &DispatchRouting,
    scope: &WorkScope<'_>,
    delivered: &Sandbox,
    authority: &SandboxCredentialAuthority,
) {
    assert!(!delivered.credential.source.is_managed());
    assert_eq!(delivered.credential.current.as_ref(), Some(authority));
    assert!(delivered.credential.pending.is_none());
    assert!(!fixture
        .store
        .due_credential_deliveries(scope, None, 50)
        .await
        .unwrap()
        .iter()
        .any(|(row, _)| row.id == delivered.id));
    assert_eq!(
        worker
            .run_due_in(
                SystemTime::now() + Duration::from_secs(31 * 86_400),
                routing
            )
            .await
            .unwrap(),
        0
    );
    let row = fixture
        .store
        .get_sandbox(&delivered.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.status, SandboxStatus::Active);
    assert_eq!(row.credential, delivered.credential);
    assert_eq!(row.runtime, delivered.runtime);
}
