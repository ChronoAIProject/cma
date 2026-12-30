use super::*;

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
        Ok((retry.key_generation == generation && retry.scope_floor == floor).then_some(retry))
    }
}

pub(in crate::store) fn read_renewal_notice(
    row: &Document,
    sandbox: &Sandbox,
) -> Result<bool, SandboxStoreError> {
    Ok(
        sandbox.status == layer2_core::sandbox::SandboxStatus::Active
            && Retry::for_sandbox(row, sandbox)?.is_some_and(|retry| retry.notice),
    )
}

pub(in crate::store) fn renewal_due() -> Document {
    doc! { "$or": [
        { "$lte": [{ "$ifNull": ["$credential_renewal.retry_at_ms", 0_i64] }, { "$toLong": "$$NOW" }] },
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

fn backoff_ms(failures: i64) -> i64 {
    match failures {
        0 | 1 => 60_000,
        2 => 120_000,
        3 => 300_000,
        _ => 900_000,
    }
}

impl MongoSandboxStore {
    pub(crate) async fn defer_credential_renewal(
        &self,
        sandbox: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        notice: bool,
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
                .projection(doc! { "credential_renewal": 1 })
                .session(&mut session)
                .await
                .map_err(unavailable)?
                .ok_or(SandboxStoreError::NotFound)?;
            let previous = Retry::for_sandbox(&row, sandbox)?;
            let failures = previous
                .as_ref()
                .map_or(1, |retry| retry.failures.saturating_add(1));
            let previously_notified = previous.as_ref().is_some_and(|retry| retry.notice);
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
                failures,
                notice: notice || previously_notified,
                retry_at_ms: now_ms.saturating_add(backoff_ms(failures)),
            };
            let outcome = write_active_credential(
                &self.sandboxes,
                &mut session,
                sandbox.id.as_str(),
                fence,
                guard,
                doc! {
                    "$set": { "credential_renewal": encoded(&retry)? },
                    "$unset": { "credential_maintenance": "" },
                },
            )
            .await
            .map_err(unavailable)?;
            if outcome != TransitionOutcome::Applied {
                return Ok(false);
            }
            if notice && !previously_notified {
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
                    "credential_renewal.retry_at_ms": { "$gt": 0_i64 },
                },
                doc! { "$set": { "credential_renewal.retry_at_ms": 0_i64 } },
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
    fn renewal_retry_grows_and_caps() {
        assert_eq!(
            [1, 2, 3, 4, i64::MAX].map(backoff_ms),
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
        let sandbox = store
            .get_sandbox(&record.requester.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let runtime = sandbox.runtime.as_ref().unwrap();
        let filter = doc! {"_id": sandbox.id.as_str()};
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {"owner_epoch": 2_i64}})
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
        assert!(read_renewal_notice(&row, &sandbox).unwrap());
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
