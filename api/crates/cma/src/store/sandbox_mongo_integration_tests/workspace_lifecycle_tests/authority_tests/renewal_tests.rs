use super::floor_tests::{
    claim_work, numbered_expiry, numbered_workspace_lease, read_claimed_workspace,
    seed_ordinary_work,
};
use super::*;

#[derive(Clone)]
enum Claim {
    Sandbox(Box<Sandbox>),
    Workspace(Box<Workspace>),
}

impl Claim {
    async fn read_with_custody(store: &MongoSandboxStore, kind: Kind) -> Self {
        match kind {
            Kind::Sandbox => Self::read(store, kind).await,
            Kind::Workspace => Self::Workspace(Box::new(read_claimed_workspace(store, kind).await)),
        }
    }

    async fn read(store: &MongoSandboxStore, kind: Kind) -> Self {
        match kind {
            Kind::Sandbox => Self::Sandbox(Box::new(
                store
                    .get_sandbox(&SandboxId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap(),
            )),
            Kind::Workspace => Self::Workspace(Box::new(
                store
                    .get_workspace(&WorkspaceId(kind.id().into()))
                    .await
                    .unwrap()
                    .unwrap(),
            )),
        }
    }

    async fn renew(&self, store: &MongoSandboxStore, until: &str) -> Option<String> {
        // Deliberately wrong caller clock: durable authority is server-based.
        match self {
            Self::Sandbox(row) => store.renew_sandbox_work(row, &at(3600), until).await,
            Self::Workspace(row) => store.renew_workspace_work(row, &at(3600), until).await,
        }
        .unwrap()
    }

    fn wrong_holder(&self) -> Self {
        let mut wrong = self.clone();
        match &mut wrong {
            Self::Sandbox(row) => row.work.lease.as_mut().unwrap().holder.push_str("-wrong"),
            Self::Workspace(row) => row.work.lease.as_mut().unwrap().holder.push_str("-wrong"),
        }
        wrong
    }
}

// Renewals may change only the two projected expiries and the numbered
// lease deadline. Check the entire persisted row and the store-clock bound.
async fn assert_numbered_renewal(
    original: &Claim,
    store: &MongoSandboxStore,
    previous: &Document,
    previous_lease: &ActiveOpLease,
    requested: &str,
) -> (Document, ActiveOpLease) {
    let clock = store.sandbox_phases("provisioning");
    let server_before = clock.server_time_ms().await.unwrap();
    let receipt = original.renew(store, requested).await.unwrap();
    let server_after = clock.server_time_ms().await.unwrap();
    let row = Kind::Workspace.row(store).await;
    let lease = numbered_workspace_lease(&row, server_before, server_after);
    assert!(lease.lease_until_ms >= previous_lease.lease_until_ms);
    let mut expected_lease = previous_lease.clone();
    expected_lease.lease_until_ms = lease.lease_until_ms;
    assert_eq!(lease, expected_lease);
    let prior_expiry = previous.get_str("work_lease_expires_at").unwrap();
    let expected_expiry = prior_expiry
        .max(requested)
        .min(numbered_expiry(&lease).as_str())
        .to_owned();
    assert!(expected_expiry.as_str() >= prior_expiry);
    assert_eq!(receipt, expected_expiry);
    let mut expected = previous.clone();
    expected.insert("work_lease_expires_at", &expected_expiry);
    expected
        .get_document_mut("op_lease")
        .unwrap()
        .insert("lease_until_ms", lease.lease_until_ms);
    expected
        .get_document_mut("record")
        .unwrap()
        .get_document_mut("work")
        .unwrap()
        .get_document_mut("lease")
        .unwrap()
        .insert("expires_at", &expected_expiry);
    assert_eq!(row, expected);
    (row, lease)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn independent_renewals_preserve_identity_revision_and_monotonic_expiry() {
    let (client, name) = database("work_renewal_authority").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    seed_ordinary_work(&first).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        let clock = first.sandbox_phases("provisioning");
        let server_before = clock.server_time_ms().await.unwrap();
        let initial_until = at(5);
        assert_eq!(
            claim_work(kind, &first, "original", at(0), initial_until.clone())
                .await
                .unwrap(),
            Some(1)
        );
        let server_after = clock.server_time_ms().await.unwrap();
        let original = Claim::read_with_custody(&first, kind).await;
        let before = kind.row(&first).await;
        assert!(original
            .wrong_holder()
            .renew(&second, &at(15))
            .await
            .is_none());
        assert_eq!(kind.row(&first).await, before);
        if matches!(kind, Kind::Workspace) {
            // e1c349dc18 and 3a836ac9f0 require the retained numbered
            // identity. d578c45416 bounds both renewals by the 5 s lease.
            let lease = numbered_workspace_lease(&before, server_before, server_after);
            assert_eq!(lease.owner_member, "original");
            assert_eq!(lease.op_fence, 1);
            assert_eq!(lease.originating_fence(), 1);
            assert_eq!(
                before.get_str("work_lease_expires_at").unwrap(),
                initial_until.min(numbered_expiry(&lease))
            );
            assert_eq!(before["record"]["work"]["lease"]["fence"].as_i64(), Some(1));
            assert!(Claim::read(&first, kind)
                .await
                .renew(&second, &at(15))
                .await
                .is_none());
            assert_eq!(kind.row(&first).await, before);

            // Cross a whole-second boundary while the first lease is live
            // so successful renewals must advance its projected expiry.
            tokio::time::sleep(Duration::from_millis(1_100)).await;
            let mut previous = before;
            let mut previous_lease = lease;
            for (index, (store, requested)) in [(&first, at(10)), (&second, at(12))]
                .into_iter()
                .enumerate()
            {
                let (renewed, current) = assert_numbered_renewal(
                    &original,
                    store,
                    &previous,
                    &previous_lease,
                    &requested,
                )
                .await;
                if index == 0 {
                    assert!(current.lease_until_ms > previous_lease.lease_until_ms);
                    assert!(
                        renewed.get_str("work_lease_expires_at").unwrap()
                            > previous.get_str("work_lease_expires_at").unwrap()
                    );
                } else {
                    // The shipped Mongo guard allows a same-millisecond
                    // renewal to preserve the five-second deadline.
                    assert!(current.lease_until_ms >= previous_lease.lease_until_ms);
                    assert!(
                        renewed.get_str("work_lease_expires_at").unwrap()
                            >= previous.get_str("work_lease_expires_at").unwrap()
                    );
                }
                previous = renewed;
                previous_lease = current;
            }
            let shorter = at(2);
            assert!(shorter.as_str() < previous.get_str("work_lease_expires_at").unwrap());
            let (renewed, current) =
                assert_numbered_renewal(&original, &second, &previous, &previous_lease, &shorter)
                    .await;
            assert_eq!(
                renewed.get_str("work_lease_expires_at").unwrap(),
                previous.get_str("work_lease_expires_at").unwrap()
            );
            let claimed = read_claimed_workspace(&second, kind).await;
            assert_eq!(
                claimed.work.lease.as_ref().unwrap().expires_at,
                renewed.get_str("work_lease_expires_at").unwrap()
            );
            assert_eq!(claimed.operation_lease(), Some(&current));
            assert!(original.renew(&first, &at(-1)).await.is_none());
            assert_eq!(kind.row(&first).await, renewed);
            let requested = at(3600);
            let (final_row, final_lease) =
                assert_numbered_renewal(&original, &first, &renewed, &current, &requested).await;
            assert_eq!(
                final_row.get_str("work_lease_expires_at").unwrap(),
                numbered_expiry(&final_lease)
            );
            assert!(numbered_expiry(&final_lease) < requested);
            continue;
        }
        let shorter = at(10);
        let longer = at(12);
        assert!(original.renew(&first, &shorter).await.is_some());
        assert!(original.renew(&second, &longer).await.is_some());
        let renewed = kind.row(&first).await;
        assert_eq!(renewed.get_str("work_lease_expires_at").unwrap(), longer);
        assert_eq!(
            renewed.get_i64("revision").unwrap(),
            before.get_i64("revision").unwrap()
        );
        assert_eq!(
            original.renew(&second, &shorter).await.as_deref(),
            Some(longer.as_str())
        );
        let claim = Claim::read(&second, kind).await;
        let lease = match claim {
            Claim::Sandbox(row) => row.work.lease.unwrap().expires_at,
            Claim::Workspace(row) => row.work.lease.unwrap().expires_at,
        };
        assert_eq!(lease, longer);
        assert!(original.renew(&first, &at(-1)).await.is_none());
        assert_eq!(kind.row(&first).await, renewed);
        // Never-activated work retains the existing expiry-only renewal API.
        let requested = at(3600);
        assert_eq!(original.renew(&first, &requested).await, Some(requested));
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn workspace_renewal_refuses_a_changed_parent_owner() {
    let (client, name) = database("work_renewal_parent").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    seed(&first).await;
    let kind = Kind::Workspace;
    kind.claim(&first, "original", at(0), at(10))
        .await
        .unwrap()
        .unwrap();
    let original = Claim::read(&first, kind).await;
    let before = kind.row(&first).await;
    first
        .sandboxes
        .update_one(
            doc! {"_id":Kind::Sandbox.id()},
            doc! {
                "$set":{"owner":"replacement-owner","record.owner":"replacement-owner"},
                "$inc":{"revision":1_i64,"record.revision":1_i64}
            },
        )
        .await
        .unwrap();
    assert!(original.renew(&second, &at(15)).await.is_none());
    assert_eq!(kind.row(&first).await, before);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn expired_original_cannot_renew_before_or_after_takeover() {
    let (client, name) = database("work_expired_renewal").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    seed_ordinary_work(&first).await;
    let mut claims = Vec::new();
    for kind in [Kind::Sandbox, Kind::Workspace] {
        claim_work(kind, &first, "original", at(0), at(3))
            .await
            .unwrap()
            .unwrap();
        let expiry_wait = match kind {
            Kind::Sandbox => Duration::from_millis(3200),
            Kind::Workspace => ActiveOpLease::LEASE_DURATION + Duration::from_millis(200),
        };
        let check_at = tokio::time::Instant::now() + expiry_wait;
        claims.push((kind, Claim::read_with_custody(&first, kind).await, check_at));
    }
    for (kind, old, check_at) in claims {
        tokio::time::sleep_until(check_at).await;
        let expired = kind.row(&first).await;
        assert!(old.renew(&first, &at(15)).await.is_none());
        assert_eq!(kind.row(&first).await, expired);
        assert_eq!(
            claim_work(kind, &second, "successor", at(0), at(10))
                .await
                .unwrap(),
            Some(2)
        );
        let successor = Claim::read_with_custody(&second, kind).await;
        let held = kind.row(&second).await;
        assert!(old.renew(&first, &at(15)).await.is_none());
        assert_eq!(kind.row(&second).await, held);
        assert!(successor.renew(&second, &at(15)).await.is_some());
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a replica set"]
async fn delayed_renewal_cannot_extend_past_its_requested_deadline() {
    let (admin, name) = database("work_delayed_renewal").await;
    let app = format!("work-renew-{}", uuid::Uuid::new_v4());
    let mut options =
        ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap())
            .await
            .unwrap();
    options.app_name = Some(app.clone());
    let client = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    seed_ordinary_work(&store).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        claim_work(kind, &store, "original", at(0), at(10))
            .await
            .unwrap()
            .unwrap();
        let original = Claim::read_with_custody(&store, kind).await;
        let before = kind.row(&store).await;
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand","mode":{"times":1_i32},
                "data":{"failCommands":["findAndModify"],"appName":&app,
                "blockConnection":true,"blockTimeMS":2200_i32}
            })
            .await
            .unwrap();
        assert!(original.renew(&store, &at(1)).await.is_none());
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint":"failCommand","mode":"off"
            })
            .await
            .unwrap();
        assert_eq!(kind.row(&store).await, before);
        assert!(original.renew(&store, &at(15)).await.is_some());
    }
    admin.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn store_clock_receipt_bounds_local_authority_for_both_worker_kinds() {
    let (client, name) = database("work_renewal_receipt").await;
    let first = MongoSandboxStore::open(&client, &name).await.unwrap();
    let second = peer(&name).await;
    seed_ordinary_work(&first).await;
    for kind in [Kind::Sandbox, Kind::Workspace] {
        assert_eq!(
            claim_work(kind, &first, "original", at(0), at(10))
                .await
                .unwrap(),
            Some(1)
        );
        let claim = Claim::read_with_custody(&first, kind).await;
        let before = kind.row(&first).await;
        let clock = second.sandbox_phases("provisioning");
        let server_before = clock.server_time_ms().await.unwrap();
        let started = std::time::Instant::now();
        let grant = match &claim {
            Claim::Sandbox(row) => {
                second
                    .renew_sandbox_authority(row, &at(3600), &at(3600))
                    .await
            }
            Claim::Workspace(row) => {
                second
                    .renew_workspace_authority(row, &at(3600), &at(3600))
                    .await
            }
        }
        .unwrap()
        .unwrap();
        let elapsed = started.elapsed();
        let server_after = clock.server_time_ms().await.unwrap();
        let renewed = kind.row(&first).await;
        match kind {
            Kind::Sandbox => {
                assert!(grant.valid_for > Duration::from_secs(13));
                assert!(grant.valid_for <= Duration::from_secs(15));
            }
            Kind::Workspace => {
                // d578c45416 measures the numbered lease at Mongo's write;
                // the ordinary projection rounds down to whole seconds.
                let lease = numbered_workspace_lease(&renewed, server_before, server_after);
                assert!(grant.valid_for > Duration::from_secs(4));
                assert!(grant.valid_for <= Duration::from_secs(5));
                assert_eq!(grant.expires_at, numbered_expiry(&lease));
                let expiry_ms = mongodb::bson::DateTime::parse_rfc3339_str(&grant.expires_at)
                    .unwrap()
                    .timestamp_millis();
                assert_eq!(
                    grant.valid_for,
                    Duration::from_millis((expiry_ms - (lease.lease_until_ms - 5_000)) as u64)
                );
                let mut expected = before.clone();
                expected.insert("work_lease_expires_at", &grant.expires_at);
                let operation = expected.get_document_mut("op_lease").unwrap();
                assert!(lease.lease_until_ms >= operation.get_i64("lease_until_ms").unwrap());
                operation.insert("lease_until_ms", lease.lease_until_ms);
                expected
                    .get_document_mut("record")
                    .unwrap()
                    .get_document_mut("work")
                    .unwrap()
                    .get_document_mut("lease")
                    .unwrap()
                    .insert("expires_at", &grant.expires_at);
                assert_eq!(renewed, expected);
            }
        }
        assert!(elapsed < grant.valid_for);
        assert_eq!(
            renewed.get_str("work_lease_expires_at").unwrap(),
            grant.expires_at
        );
        let refused = match claim.wrong_holder() {
            Claim::Sandbox(row) => {
                second
                    .renew_sandbox_authority(&row, &at(-3600), &at(15))
                    .await
            }
            Claim::Workspace(row) => {
                second
                    .renew_workspace_authority(&row, &at(-3600), &at(15))
                    .await
            }
        }
        .unwrap();
        assert!(refused.is_none());
        assert_eq!(kind.row(&first).await, renewed);
    }
    client.database(&name).drop().await.unwrap();
}
