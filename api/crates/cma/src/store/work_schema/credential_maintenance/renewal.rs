use super::*;
use cma_auth::auth::owner_renewal_rules::{
    next_renewal_hold, renewal_notice_due, renewal_notice_visible, renewal_scope_matches,
    renewal_wake_is_current,
};

mod wake_revision_rules;
use wake_revision_rules::{stored_wake_revision, WakeRevisionField};

const WAKE_REVISION: &str = "credential_renewal_wake_revision";
const CLAIM_WAKE_REVISION: &str = "credential_maintenance_wake_revision";

// formal: core — Project the MongoDB BSON field and preserve the field-specific corruption detail. | wake_revision_rules::stored_wake_revision
pub(super) fn read_wake_revision(row: &Document, field: &str) -> Result<i64, SandboxStoreError> {
    let observed = match row.get(field) {
        None => WakeRevisionField::Missing,
        Some(mongodb::bson::Bson::Int64(revision)) => WakeRevisionField::Signed(*revision),
        Some(_) => WakeRevisionField::WrongType,
    };
    stored_wake_revision(observed)
        .ok_or_else(|| SandboxStoreError::Corrupt(format!("invalid {field}")))
}

// formal: blocked — Advance the owner fence even if the first hold is still being examined. | renewal_wake_result
pub(in crate::store) fn renewal_wake_update() -> Vec<Document> {
    vec![doc! { "$set": {
        WAKE_REVISION: { "$toLong": { "$add": [{ "$ifNull": ["$credential_renewal_wake_revision", 0_i64] }, 1_i64] } },
        "credential_renewal": { "$cond": [
            { "$eq": [{ "$type": "$credential_renewal" }, "object"] },
            { "$mergeObjects": ["$credential_renewal", { "retry_at_ms": 0_i64 }] },
            { "$ifNull": ["$credential_renewal", "$$REMOVE"] },
        ] },
    } }]
}

pub(super) fn claim_wake_revision_fields(row: &Document) -> Result<Document, SandboxStoreError> {
    Ok(doc! { CLAIM_WAKE_REVISION: read_wake_revision(row, WAKE_REVISION)? })
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Retry {
    key_generation: i64,
    scope_floor: i64,
    failures: i64,
    notice: bool,
    retry_at_ms: i64,
}

impl Retry {
    fn for_sandbox(row: &Document, sandbox: &Sandbox) -> Result<Option<Self>, SandboxStoreError> {
        let Some(observed) = row.get("credential_renewal") else {
            return Ok(None);
        };
        let retry: Self = mongodb::bson::deserialize_from_bson(observed.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let generation = signed(
            sandbox.credential.key_generation,
            "credential key generation",
        )
        .map_err(SandboxStoreError::Corrupt)?;
        let floor = signed(
            sandbox.credential.service_access_generation_floor(),
            "credential scope floor",
        )
        .map_err(SandboxStoreError::Corrupt)?;
        Ok(renewal_scope_matches(
            (retry.key_generation, retry.scope_floor),
            (generation, floor),
        )
        .then_some(retry))
    }
}

// formal: core — Decode an active Sandbox's matching persisted hold before projecting its notice. | renewal_notice_visibility
pub(in crate::store) fn read_renewal_notice(
    row: &Document,
    sandbox: &Sandbox,
) -> Result<bool, SandboxStoreError> {
    let active = sandbox.status.accepts_work();
    let matching_hold = if active {
        Retry::for_sandbox(row, sandbox)?
    } else {
        None
    };
    Ok(renewal_notice_visible(
        active,
        matching_hold.map(|retry| retry.notice),
    ))
}

pub(in crate::store) fn renewal_has_hold(
    row: &Document,
    sandbox: &Sandbox,
) -> Result<bool, SandboxStoreError> {
    Ok(Retry::for_sandbox(row, sandbox)?.is_some())
}

pub(in crate::store) fn renewal_due() -> Document {
    renewal_due_at(mongodb::bson::Bson::Document(doc! { "$toLong": "$$NOW" }))
}

fn renewal_due_at(now: mongodb::bson::Bson) -> Document {
    doc! { "$or": [
        { "$lte": [{ "$ifNull": ["$credential_renewal.retry_at_ms", 0_i64] }, now] },
        { "$ne": ["$credential_renewal.key_generation", "$record.credential.key_generation"] },
        { "$ne": [
            "$credential_renewal.scope_floor",
            { "$ifNull": [
                "$record.credential.service_scope.credential_generation_floor",
                { "$ifNull": [{ "$arrayElemAt": ["$record.credential.service_grants.credential_generation_floor", -1_i64] }, 0_i64] },
            ] },
        ] },
    ] }
}

impl MongoSandboxStore {
    pub(crate) async fn defer_credential_renewal(
        &self,
        sandbox: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        approval_required: bool,
    ) -> Result<(), SandboxStoreError> {
        let (fence, guard) = active_grant_filter(sandbox, grant)?;
        let now_ms = self.sandbox_phases("active").server_time_ms().await?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        sandbox_mongo::start_transaction(&mut session)
            .await
            .map_err(unavailable)?;
        let result = async {
            let row = self
                .sandboxes
                .find_one(doc! { "_id": sandbox.id.as_str() })
                .projection(
                    doc! { "credential_renewal": 1, WAKE_REVISION: 1, CLAIM_WAKE_REVISION: 1 },
                )
                .session(&mut session)
                .await
                .map_err(unavailable)?
                .ok_or(SandboxStoreError::NotFound)?;
            let wake_current = renewal_wake_is_current(
                read_wake_revision(&row, CLAIM_WAKE_REVISION)?,
                read_wake_revision(&row, WAKE_REVISION)?,
            );
            let release = doc! { "credential_maintenance": "", CLAIM_WAKE_REVISION: "" };
            if !wake_current {
                let outcome = write_active_credential(
                    &self.sandboxes,
                    &mut session,
                    sandbox.id.as_str(),
                    fence,
                    guard,
                    doc! { "$unset": release },
                )
                .await
                .map_err(unavailable)?;
                return Ok(outcome == TransitionOutcome::Applied);
            }
            let previous = Retry::for_sandbox(&row, sandbox)?;
            let now_seconds = u64::try_from(now_ms).map_err(unavailable)? / 1_000;
            let expiry = sandbox
                .credential
                .current
                .as_ref()
                .and_then(|key| layer2_core::seconds_from_rfc3339(&key.expires_at));
            let announce = renewal_notice_due(
                approval_required,
                sandbox.needs_service_access_credential(),
                expiry,
                now_seconds,
            );
            let hold = next_renewal_hold(
                previous.map(|retry| (retry.failures, retry.notice)),
                announce,
                now_ms,
            );
            let retry = Retry {
                key_generation: signed(
                    sandbox.credential.key_generation,
                    "credential key generation",
                )
                .map_err(SandboxStoreError::Corrupt)?,
                scope_floor: signed(
                    sandbox.credential.service_access_generation_floor(),
                    "credential scope floor",
                )
                .map_err(SandboxStoreError::Corrupt)?,
                failures: hold.failures,
                notice: hold.notice,
                retry_at_ms: hold.retry_at_ms,
            };
            let outcome = write_active_credential(
                &self.sandboxes,
                &mut session,
                sandbox.id.as_str(),
                fence,
                guard,
                doc! {
                    "$set": { "credential_renewal": encoded(&retry)? },
                    "$unset": release,
                },
            )
            .await
            .map_err(unavailable)?;
            if outcome != TransitionOutcome::Applied {
                return Ok(false);
            }
            if hold.append_notice {
                let now = std::time::UNIX_EPOCH
                    + std::time::Duration::from_millis(u64::try_from(now_ms).map_err(unavailable)?);
                super::super::super::sandbox_events::append_in_transaction(
                    self,
                    &mut session,
                    &sandbox.id,
                    layer2_core::rfc3339_at(now),
                    SandboxEventKind::CredentialRenewalApprovalRequired {
                        key_generation: sandbox.credential.key_generation,
                    },
                )
                .await
                .map_err(ApplyError::from)
                .map_err(store_error)?;
            }
            Ok(true)
        }
        .await;
        match result {
            Ok(true) => commit(&mut session).await,
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                result.map(|_| ())
            }
        }
    }
}

#[async_trait::async_trait]
impl cma_auth::auth::SandboxRenewalWake for MongoSandboxStore {
    async fn wake_sandbox_renewals(
        &self,
        owner: &layer2_core::SubjectId,
    ) -> Result<(), layer2_core::StoreError> {
        self.sandboxes
            .update_many(
                doc! {
                    "owner": owner.as_str(),
                    "status": "active",
                    "$and": [
                        { "$or": [
                            { "record.credential.source.kind": { "$in": ["managed", "managed_connection"] } },
                            { "record.credential.source.kind": { "$exists": false } },
                        ] },
                        { "$or": [
                            { "credential_renewal": { "$exists": true } },
                            { "credential_maintenance": { "$exists": true } },
                        ] },
                    ],
                },
                renewal_wake_update(),
            )
            .await
            .map_err(|_| {
                layer2_core::StoreError::Unavailable(
                    "Sandbox credential renewal wake could not be stored".into(),
                )
            })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_revision_preserves_the_bson_type_and_nonnegative_boundary() {
        use mongodb::bson::Bson;

        for field in [WAKE_REVISION, CLAIM_WAKE_REVISION] {
            assert_eq!(read_wake_revision(&doc! {}, field).unwrap(), 0);
            for revision in [0_i64, 1, i64::MAX] {
                assert_eq!(
                    read_wake_revision(&doc! { field: Bson::Int64(revision) }, field).unwrap(),
                    revision
                );
            }
            for value in [
                Bson::Int64(i64::MIN),
                Bson::Int64(-1),
                Bson::Int32(0),
                Bson::Double(0.0),
                Bson::Null,
                Bson::String("0".into()),
            ] {
                assert!(matches!(
                    read_wake_revision(&doc! { field: value }, field),
                    Err(SandboxStoreError::Corrupt(detail)) if detail == format!("invalid {field}")
                ));
            }
        }
    }

    #[test]
    fn renewal_retry_grows_and_caps() {
        assert_eq!(
            [
                None,
                Some((1, false)),
                Some((2, false)),
                Some((3, false)),
                Some((i64::MAX, false))
            ]
            .map(|previous| next_renewal_hold(previous, false, 0).retry_at_ms),
            [60_000, 120_000, 300_000, 900_000, 900_000]
        );
    }

    #[tokio::test]
    #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
    async fn mongo_renewal_hold_survives_reopen_and_events_are_deduplicated() {
        use cma_auth::auth::SandboxRenewalWake as _;
        use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};

        let (client, database, store, record) =
            crate::store::agent_access_requests::tests::approved_scoped_fixture().await;
        let mut sandbox = store
            .get_sandbox(&record.requester.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let initial_now = store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        let expires =
            std::time::UNIX_EPOCH + std::time::Duration::from_millis((initial_now + 60_000) as u64);
        sandbox.credential.current.as_mut().unwrap().expires_at = layer2_core::rfc3339_at(expires);
        store.sandboxes.update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&sandbox).unwrap()},
        ).await.unwrap();
        let runtime = sandbox.runtime.as_ref().unwrap();
        let filter = doc! {"_id": sandbox.id.as_str()};
        store
            .sandboxes
            .update_one(
                filter.clone(),
                doc! {"$set": {
                    "owner_epoch": 2_i64,
                    "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
                }},
            )
            .await
            .unwrap();
        let now = store
            .sandbox_phases("active")
            .server_time_ms()
            .await
            .unwrap();
        let grant = CredentialMaintenanceGrant {
            member: "renewing-manager".into(),
            owner_epoch: 2,
            generation: i64::try_from(runtime.provision_generation.unwrap()).unwrap(),
            boot_id: runtime.boot_id.clone().unwrap(),
            write_fence: i64::try_from(
                sandbox
                    .operation_lease()
                    .map_or(HISTORICAL_CREDENTIAL_WIRE_FENCE, |lease| lease.op_fence),
            )
            .unwrap(),
            lease_until_ms: now + 15_000,
        };
        // A sign-in before the first hold has no retry row to reset. It must
        // still fence the stale observation and free the claim for a new pass.
        assert!(store
            .claim_credential_maintenance(&sandbox, &grant)
            .await
            .unwrap());
        store.wake_sandbox_renewals(&sandbox.owner).await.unwrap();
        store
            .defer_credential_renewal(&sandbox, &grant, true)
            .await
            .unwrap();
        let after_wake = store
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(!after_wake.contains_key("credential_renewal"));
        assert!(!after_wake.contains_key("credential_maintenance"));

        let grant = CredentialMaintenanceGrant {
            member: "renewing-after-wake".into(),
            lease_until_ms: store
                .sandbox_phases("active")
                .server_time_ms()
                .await
                .unwrap()
                + 15_000,
            ..grant
        };
        assert!(store
            .claim_credential_maintenance(&sandbox, &grant)
            .await
            .unwrap());
        store
            .defer_credential_renewal(&sandbox, &grant, true)
            .await
            .unwrap();
        let reopened = MongoSandboxStore::open(&client, &database).await.unwrap();
        let row = reopened
            .sandboxes
            .find_one(filter.clone())
            .await
            .unwrap()
            .unwrap();
        let retry = Retry::for_sandbox(&row, &sandbox).unwrap().unwrap();
        assert_eq!(retry.failures, 1);
        assert!(retry.retry_at_ms >= now + 60_000);
        // Use the exact production Mongo expression with an injected clock.
        for (sample, eligible) in [
            (retry.retry_at_ms - 60_000 + 16_000, false),
            (retry.retry_at_ms - 1, false),
            (retry.retry_at_ms, true),
        ] {
            assert_eq!(
                reopened
                    .sandboxes
                    .count_documents(doc! {
                        "_id": sandbox.id.as_str(),
                        "$expr": renewal_due_at(mongodb::bson::Bson::Int64(sample)),
                    })
                    .await
                    .unwrap(),
                u64::from(eligible),
            );
        }
        assert!(read_renewal_notice(&row, &sandbox).unwrap());
        let mut paused = sandbox.clone();
        paused.status = layer2_core::sandbox::SandboxStatus::Paused;
        assert!(!read_renewal_notice(&row, &paused).unwrap());
        let next_generation = retry.key_generation + 1;
        let next_floor = retry.scope_floor + 1;
        for (field, value, original) in [
            (
                "credential_renewal.key_generation",
                next_generation,
                retry.key_generation,
            ),
            (
                "credential_renewal.scope_floor",
                next_floor,
                retry.scope_floor,
            ),
        ] {
            reopened
                .sandboxes
                .update_one(filter.clone(), doc! {"$set": {field: value}})
                .await
                .unwrap();
            assert_eq!(
                reopened
                    .sandboxes
                    .count_documents(doc! {
                        "_id": sandbox.id.as_str(),
                        "$expr": renewal_due_at(mongodb::bson::Bson::Int64(retry.retry_at_ms - 1)),
                    })
                    .await
                    .unwrap(),
                1,
            );
            let changed = reopened
                .sandboxes
                .find_one(filter.clone())
                .await
                .unwrap()
                .unwrap();
            assert!(!read_renewal_notice(&changed, &sandbox).unwrap());
            reopened
                .sandboxes
                .update_one(filter.clone(), doc! {"$set": {field: original}})
                .await
                .unwrap();
        }
        assert!(!reopened
            .claim_credential_maintenance(&sandbox, &grant)
            .await
            .unwrap());

        reopened
            .wake_sandbox_renewals(&layer2_core::SubjectId::new("another-owner"))
            .await
            .unwrap();
        assert!(!reopened
            .claim_credential_maintenance(&sandbox, &grant)
            .await
            .unwrap());
        reopened
            .wake_sandbox_renewals(&sandbox.owner)
            .await
            .unwrap();
        let next = CredentialMaintenanceGrant {
            member: "successor-manager".into(),
            lease_until_ms: reopened
                .sandbox_phases("active")
                .server_time_ms()
                .await
                .unwrap()
                + 15_000,
            ..grant.clone()
        };
        assert!(reopened
            .claim_credential_maintenance(&sandbox, &next)
            .await
            .unwrap());
        reopened
            .defer_credential_renewal(&sandbox, &grant, true)
            .await
            .unwrap();
        reopened
            .defer_credential_renewal(&sandbox, &next, true)
            .await
            .unwrap();
        let row = reopened.sandboxes.find_one(filter).await.unwrap().unwrap();
        assert_eq!(
            Retry::for_sandbox(&row, &sandbox)
                .unwrap()
                .unwrap()
                .failures,
            2
        );
        let events = reopened.sandbox_events(&sandbox.id, 0, 50).await.unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event.kind,
                    SandboxEventKind::CredentialRenewalApprovalRequired { key_generation }
                        if key_generation == sandbox.credential.key_generation
                ))
                .count(),
            1
        );
        client.database(&database).drop().await.unwrap();
    }
}
