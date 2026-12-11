use super::*;

#[derive(Default)]
struct RecordingLegacy {
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl SandboxFundingAdapter for RecordingLegacy {
    async fn ensure_coverage(
        &self,
        _: &layer2_core::sandbox::Sandbox,
        _: std::time::SystemTime,
    ) -> Result<Option<u64>, crate::sandbox::funding::FundingError> {
        self.calls.lock().unwrap().push("coverage");
        Ok(Some(37))
    }

    async fn settle(
        &self,
        _: &layer2_core::sandbox::Sandbox,
        _: std::time::SystemTime,
    ) -> Result<(), crate::sandbox::funding::FundingError> {
        self.calls.lock().unwrap().push("settle");
        Ok(())
    }

    async fn renew_due(
        &self,
        _: std::time::SystemTime,
    ) -> Result<usize, crate::sandbox::funding::FundingError> {
        self.calls.lock().unwrap().push("renew");
        Ok(7)
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn c6_sweep_isolates_owner_outage_and_legacy_billing_rows() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_c6_sweep_isolation_{}", uuid::Uuid::new_v4().simple());
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut healthy = crate::sandbox::funding::tests::sandbox();
    healthy.revision = 1;
    healthy.runtime.as_mut().unwrap().provision_generation = Some(1);
    healthy.lifecycle.home = None;
    store.create_sandbox(healthy.clone()).await.unwrap();
    let mut unavailable = healthy.clone();
    unavailable.id = layer2_core::SandboxId("sbx_00000000000000000000000000000000".into());
    unavailable.owner = layer2_core::SubjectId::new("synthetic-unavailable-owner");
    unavailable.name = "unavailable-owner".into();
    store.create_sandbox(unavailable.clone()).await.unwrap();

    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: healthy.owner.to_string(),
        kind: OwnerKind::User,
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let eligible = standing(&owner, now, now + 90_000);
    let replies = Arc::new(Mutex::new(VecDeque::from([eligible])));
    let (authority, server) = standing_server(&store, &owner, replies.clone()).await;
    authority.refresh(&owner, None).await.unwrap();

    let mut legacy = crate::sandbox::funding::SandboxBillingState::new(&healthy, 1);
    store.save_sandbox_billing_state(&mut legacy).await.unwrap();
    let legacy_adapter = Arc::new(RecordingLegacy::default());
    let port = Arc::new(RecordingControl::default());
    port.results
        .lock()
        .unwrap()
        .push_back(HoldResult::AlreadyApplied);
    let worker = StandingReconciler::new(legacy_adapter.clone(), authority, Some(port.clone()));
    let tick = UNIX_EPOCH + Duration::from_millis(now);
    assert_eq!(
        worker.ensure_coverage(&healthy, tick).await.unwrap(),
        Some(37)
    );
    worker.settle(&healthy, tick).await.unwrap();
    assert_eq!(worker.renew_due(tick).await.unwrap(), 7);
    assert_eq!(
        *legacy_adapter.calls.lock().unwrap(),
        ["coverage", "settle", "renew"]
    );

    let calls = port.calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].sandbox_id, healthy.id);
    drop(calls);
    let rows = store.sandbox_standing_records();
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3);
    assert_eq!(
        rows.count_documents(doc! { "_id": { "funding_intent_v2": unavailable.id.as_str() } })
            .await
            .unwrap(),
        0
    );
    let ready = doc! { "_id": { "funding_intent_v2": healthy.id.as_str() } };
    let updated = rows
        .update_one(ready, doc! { "$set": { "retry_at": 0_i64 } })
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    assert_eq!(
        store
            .due_sandbox_billing_states(now / 1000, 64)
            .await
            .unwrap(),
        vec![legacy]
    );

    server.abort();
    client.database(&name).drop().await.unwrap();
}
