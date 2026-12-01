use super::harness::fenced_mongo::Fixture;
use super::*;
use layer2_core::agent_ownership::WorkScope;
use mongodb::bson::{self, doc};

pub(super) async fn assert_live_scope_revision_discovered(
    fixture: &Fixture,
    scope: &WorkScope<'_>,
    current: &Sandbox,
) {
    let due = fixture
        .store
        .due_credential_deliveries(scope, None, 50)
        .await
        .unwrap();
    assert!(due.iter().all(|(candidate, _)| candidate.id != current.id));
    let mut revised = current.clone();
    let mut services = revised.credential.effective_reaches();
    services.push(ServiceId::new("fixture-extra-service"));
    let revision = revised
        .revise_live_service_access(&current.owner, &services, current.updated_at.clone())
        .unwrap();
    assert_eq!(revised.status, SandboxStatus::Active);
    assert_eq!(revised.runtime, current.runtime);
    assert_eq!(revised.lifecycle, current.lifecycle);
    assert!(revised.needs_service_access_credential());
    assert!(revised.credential.next_generation().unwrap() > revision.credential_generation_floor);
    let updated = fixture.rows.update_one(
        doc! { "_id": revised.id.as_str(), "revision": i64::try_from(current.revision).unwrap() },
        doc! { "$set": {
            "record": bson::serialize_to_document(&revised).unwrap(),
            "revision": i64::try_from(revised.revision).unwrap(),
            "work_pending": revised.work.step.is_pending(),
            "work_ready_at": &revised.work.ready_at,
        } },
    ).await.unwrap();
    assert_eq!(updated.matched_count, 1);
    let due = fixture
        .store
        .due_credential_deliveries(scope, None, 50)
        .await
        .unwrap();
    assert!(due
        .iter()
        .any(|(candidate, epoch)| candidate.id == revised.id
            && *epoch == 2
            && candidate.credential == revised.credential
            && candidate.runtime == current.runtime));
}
