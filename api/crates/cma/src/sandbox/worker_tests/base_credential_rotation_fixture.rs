pub(super) async fn assert_rotation_due_uses_age_or_expiry(
    fixture: &Fixture,
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
) {
    let now = SystemTime::now();
    let slack = Duration::from_secs(30);
    let due_times = [
        (
            now - CREDENTIAL_ROTATION_AGE + slack,
            now + Duration::from_secs(86_400),
            false,
        ),
        (
            now - CREDENTIAL_ROTATION_AGE - slack,
            now + Duration::from_secs(86_400),
            true,
        ),
        (now, now + CREDENTIAL_EXPIRY_MARGIN + slack, false),
        (now, now + CREDENTIAL_EXPIRY_MARGIN - slack, true),
    ];
    for (issued, expires, expected) in due_times {
        let updated = fixture
            .rows
            .update_one(
                doc! { "_id": sandbox.id.as_str() },
                doc! { "$set": {
                    "record.credential.current.issued_at": rfc3339_at(issued),
                    "record.credential.current.expires_at": rfc3339_at(expires),
                } },
            )
            .await
            .unwrap();
        assert_eq!(updated.matched_count, 1);
        let due = fixture
            .store
            .due_credential_deliveries(scope, None, 50)
            .await
            .unwrap();
        assert_eq!(
            due.iter().any(|(candidate, _)| candidate.id == sandbox.id),
            expected
        );
    }
    let restored = fixture.rows.update_one(
        doc! { "_id": sandbox.id.as_str() },
        doc! { "$set": { "record.credential.current": mongodb::bson::serialize_to_document(sandbox.credential.current.as_ref().unwrap()).unwrap() } },
    ).await.unwrap();
    assert_eq!(restored.matched_count, 1);
}

pub(super) async fn open_numbered_create_fixture(
) -> (mongodb::Database, crate::store::MongoSandboxStore) {
    use crate::store::{DefaultProfileSpec, MongoProfileStore, MongoSandboxStore};
    use layer2_core::profiles::ThinkingEffort;

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    MongoProfileStore::open(database.client(), database.name())
        .await
        .unwrap()
        .seed_default_profiles(
            &DefaultProfileSpec {
                cpu_millis: 1_000,
                memory_mib: 1_024,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &layer2_core::profiles::PublicValueTestScanner([]),
        )
        .await
        .unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    (database, store)
}

pub(super) async fn admit_numbered_create(
    store: &crate::store::MongoSandboxStore,
    mut parent: Sandbox,
) -> crate::sandbox::worker::fenced_timeout::OperationContext {
    use layer2_core::sandbox::store::{
        SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore,
    };

    parent.work.execution.get_or_insert_with(Default::default);
    let id = parent.id.clone();
    let name = parent.name.clone();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                parent,
                SandboxAdmissionName::Allocate(name),
                1,
                layer2_core::now_rfc3339(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ProvisionSandbox);
    ctx
}
