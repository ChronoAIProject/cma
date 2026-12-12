use tracing::instrument::WithSubscriber;
use tracing_subscriber::prelude::*;

use super::*;

struct OwnerOutageConsumed(Arc<tokio::sync::Notify>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for OwnerOutageConsumed {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        struct Message(String);
        impl tracing::field::Visit for Message {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }

        let mut message = Message(String::new());
        event.record(&mut message);
        if message.0.trim_matches('"') == "Sandbox standing observation unavailable" {
            self.0.notify_one();
        }
    }
}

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
    let outage_consumed = Arc::new(tokio::sync::Notify::new());
    let release_healthy = outage_consumed.clone();
    let failed_subject = unavailable.owner.to_string();
    let route = get(
        move |Query(query): Query<std::collections::HashMap<String, String>>| {
            let release_healthy = release_healthy.clone();
            let failed_subject = failed_subject.clone();
            let eligible = eligible.clone();
            async move {
                let subject = &query["owner_subject"];
                if subject == &failed_subject {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                assert_eq!(subject, &eligible.owner_ref.subject);
                // Release only after the sweep has consumed the failed result.
                release_healthy.notified().await;
                ([("cache-control", "no-store")], axum::Json(eligible)).into_response()
            }
        },
    );
    let (authority, server) = standing_server_for_route(&store, &owner, route).await;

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
    let trace = tracing_subscriber::registry().with(OwnerOutageConsumed(outage_consumed));
    assert_eq!(
        worker.renew_due(tick).with_subscriber(trace).await.unwrap(),
        8
    );
    assert_eq!(
        *legacy_adapter.calls.lock().unwrap(),
        ["coverage", "settle", "renew"]
    );

    {
        let calls = port.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].sandbox_id, healthy.id);
    }
    let rows = store.sandbox_standing_records();
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3);
    let retained = rows
        .find_one(doc! { "_id": identity(&owner) })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.get_str("observed_at_ms").unwrap(), now.to_string());
    let failed_owner = OwnerRef {
        subject: unavailable.owner.to_string(),
        ..owner.clone()
    };
    assert!(rows
        .find_one(doc! { "_id": identity(&failed_owner) })
        .await
        .unwrap()
        .is_none());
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn shadow_sweep_filters_sandboxes_and_wraps_without_repeating_recent_reads() {
    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!(
        "cma_standing_shadow_pages_{}",
        uuid::Uuid::new_v4().simple()
    );
    let database = client.database(&name);
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let sandboxes = database.collection::<Document>("sandboxes");
    let mut sandbox = crate::sandbox::funding::tests::sandbox();
    sandbox.revision = 1;
    sandbox.runtime.as_mut().unwrap().provision_generation = Some(1);
    sandbox.lifecycle.home = None;
    let first = "synthetic-shadow-first";
    let second = "synthetic-shadow-second";
    let wrapped = "synthetic-shadow-wrapped";
    for index in 16..82 {
        let subject = if index == 80 { second } else { first };
        sandbox.id = layer2_core::SandboxId(format!("sbx_{index:032x}"));
        sandbox.owner = layer2_core::SubjectId::new(subject);
        sandbox.name = format!("shadow-{index}");
        store.create_sandbox(sandbox.clone()).await.unwrap();
    }
    for (index, subject, fields) in [
        (0, "synthetic-shadow-paused", doc! {"status": "paused"}),
        (1, wrapped, doc! {"status": "provisioning"}),
        (
            2,
            "synthetic-shadow-quarantined",
            doc! {"retained_sandbox_quarantine": {"reason": "invalid_retained_sandbox"}},
        ),
    ] {
        sandbox.id = layer2_core::SandboxId(format!("sbx_{index:032x}"));
        sandbox.owner = layer2_core::SubjectId::new(subject);
        sandbox.name = format!("shadow-filtered-{index}");
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let result = sandboxes
            .update_one(doc! {"_id": sandbox.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        assert_eq!(result.matched_count, 1);
    }

    let calls = Arc::new(Mutex::new(Vec::<String>::new()));
    let recorded = calls.clone();
    let owner = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: first.into(),
        kind: OwnerKind::User,
    };
    let route_owner = owner.clone();
    let route = get(
        move |Query(query): Query<std::collections::HashMap<String, String>>| {
            let mut owner = route_owner.clone();
            let recorded = recorded.clone();
            async move {
                owner.subject = query["owner_subject"].clone();
                recorded.lock().unwrap().push(owner.subject.clone());
                let now = crate::sandbox::funding::standing::wall_ms().unwrap();
                (
                    [("cache-control", "no-store")],
                    axum::Json(standing(&owner, now, now + 90_000)),
                )
                    .into_response()
            }
        },
    );
    let (authority, server) = standing_server_for_route(&store, &owner, route).await;
    let shadow = StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, None);
    let tick = std::time::SystemTime::now();
    assert_eq!(shadow.renew_due(tick).await.unwrap(), 1);
    assert_eq!(calls.lock().unwrap().as_slice(), &[first]);
    assert_eq!(shadow.renew_due(tick).await.unwrap(), 1);
    assert_eq!(calls.lock().unwrap().as_slice(), &[first, second]);

    let activated = sandboxes
        .update_one(
            doc! {"_id": format!("sbx_{:032x}", 1)},
            doc! {"$set": {"status": "active"}},
        )
        .await
        .unwrap();
    assert_eq!(activated.matched_count, 1);
    assert_eq!(shadow.renew_due(tick).await.unwrap(), 1);
    assert_eq!(calls.lock().unwrap().as_slice(), &[first, second, wrapped]);

    let rows = store.sandbox_standing_records();
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 3);
    assert_eq!(
        rows.count_documents(doc! {"_id.funding_intent_v2": {"$exists": true}})
            .await
            .unwrap(),
        0
    );
    server.abort();
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn organization_standing_fences_paid_admission_and_hold_delivery() {
    use layer2_core::{
        resource_access::{
            OrganizationOwnershipEvidence, ResourceActor, ResourceOwner, ResourcePolicyRecord,
        },
        sandbox::financial_admission::{
            FinancialAdmission, FinancialAdmissionError, FinancialPayer, SpendingAction,
        },
        SandboxId, SubjectId,
    };

    let client = Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let name = format!("cma_standing_kinds_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let store = Arc::new(MongoSandboxStore::open(&client, &name).await.unwrap());
    let mut personal = crate::sandbox::funding::tests::sandbox();
    personal.revision = 1;
    personal.runtime.as_mut().unwrap().provision_generation = Some(1);
    personal.lifecycle.home = None;
    store.create_sandbox(personal.clone()).await.unwrap();
    let mut organization = personal.clone();
    organization.id = SandboxId("sbx_00000000000000000000000000000001".into());
    organization.name = "synthetic-organization".into();
    store.create_sandbox(organization.clone()).await.unwrap();

    let subject = organization.owner.clone();
    let policy = ResourcePolicyRecord {
        sandbox_id: organization.id.clone(),
        sandbox_created_at: organization.created_at.clone(),
        owner: ResourceOwner::Organization {
            subject: subject.clone(),
        },
        organization_evidence: Some(OrganizationOwnershipEvidence {
            issuer: "https://identity.example".into(),
            organization: subject.clone(),
            admitted_by: ResourceActor::Human {
                subject: SubjectId::new("synthetic-admin"),
            },
            verified_at: organization.created_at.clone(),
        }),
        revision: 1,
    };
    database
        .collection::<Document>("resource_policies")
        .insert_one(doc! {
            "_id": organization.id.as_str(),
            "document_schema_version": 1_i64,
            "owner_kind": "organization",
            "owner_subject": subject.as_str(),
            "revision": 1_i64,
            "record": cma_am_mongo_primitives::record_bson(&policy).unwrap(),
        })
        .await
        .unwrap();

    let user = OwnerRef {
        issuer: "https://identity.example".into(),
        subject: subject.to_string(),
        kind: OwnerKind::User,
    };
    let org = OwnerRef {
        kind: OwnerKind::Organization,
        ..user.clone()
    };
    let now = crate::sandbox::funding::standing::wall_ms().unwrap();
    let eligible = standing(&user, now, now + 90_000);
    let mut restricted = standing(&org, now, now + 90_000);
    restricted.account_ref = "synthetic-organization-account".into();
    restricted.funding_state = FundingState::Restricted;
    restricted.reason_code = Reason::BufferExceeded;
    restricted.allowed_actions.retain(|action| !action.spends());
    let route = get(
        move |Query(query): Query<std::collections::HashMap<String, String>>| {
            let standing = match query.get("owner_kind").map(String::as_str) {
                Some("user") => eligible.clone(),
                Some("organization") => restricted.clone(),
                _ => return std::future::ready(StatusCode::BAD_REQUEST.into_response()),
            };
            std::future::ready(
                ([("cache-control", "no-store")], axum::Json(standing)).into_response(),
            )
        },
    );
    let (mut authority, server) = standing_server_for_route(&store, &user, route).await;
    Arc::get_mut(&mut authority).unwrap().enforcement = true;
    authority
        .require_current(
            FinancialPayer::for_sandbox(&personal),
            SpendingAction::ContinueCompute,
        )
        .await
        .unwrap();
    assert!(matches!(
        authority
            .require_current(
                FinancialPayer::for_sandbox(&organization),
                SpendingAction::NewConversation,
            )
            .await,
        Err(FinancialAdmissionError::Restricted { account_ref, .. })
            if account_ref == "synthetic-organization-account"
    ));

    let port = Arc::new(RecordingControl::default());
    port.results
        .lock()
        .unwrap()
        .extend([HoldResult::AlreadyApplied, HoldResult::AlreadyApplied]);
    let worker =
        StandingReconciler::new(Arc::new(NoopFundingAdapter), authority, Some(port.clone()));
    worker
        .renew_due(std::time::SystemTime::now())
        .await
        .unwrap();
    let calls = port.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    for (sandbox, action) in [
        (personal, HoldAction::Clear),
        (organization, HoldAction::Restrict),
    ] {
        let delivered = calls
            .iter()
            .find(|intent| intent.sandbox_id == sandbox.id)
            .unwrap();
        assert_eq!(delivered.identity().unwrap().action, action);
    }

    let rows = store.sandbox_standing_records();
    assert_eq!(rows.count_documents(doc! {}).await.unwrap(), 4);
    server.abort();
    database.drop().await.unwrap();
}
