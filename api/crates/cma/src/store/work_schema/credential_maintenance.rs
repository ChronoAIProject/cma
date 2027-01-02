use super::*;
use crate::sandbox::worker::credential_rotation::{
    credential_delivery_projection, retained_pending_requires_replacement,
    CredentialMaintenanceGrant, HISTORICAL_CREDENTIAL_WIRE_FENCE,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    sandbox_mongo::{self, signed},
    MongoSandboxStore,
};
use cma_am_mongo_primitives::guarded::{
    transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::{
    RuntimeBinding, SandboxCredentialAuthority, SandboxEventKind, SandboxStatus,
};
use mongodb::{bson::doc, ClientSession};

mod renewal;
pub(in crate::store) use renewal::{
    read_renewal_notice, renewal_due, renewal_has_hold, renewal_wake_update,
};

pub(in crate::store) fn active_grant_filter(
    sandbox: &Sandbox,
    grant: &CredentialMaintenanceGrant,
) -> Result<(Option<u64>, Document), SandboxStoreError> {
    let binding = sandbox
        .runtime
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let fence = credential_fence(sandbox, binding, grant)?;
    let predicate = doc! { "$and": [
        credential_source(sandbox, binding, grant)?,
        doc! { "$expr": { "$and": [
            { "$eq": ["$credential_maintenance", { "$literal": encoded(grant)? }] },
            { "$gt": ["$credential_maintenance.lease_until_ms", { "$toLong": "$$NOW" }] },
        ] } },
    ] };
    Ok((fence, predicate))
}

pub(in crate::store) async fn write_active_credential(
    rows: &mongodb::Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    fence: Option<u64>,
    predicate: Document,
    mutation: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    if let Some(fence) = fence {
        return transition_with_fence_where(
            rows, session, id, fence, "active", predicate, mutation,
        )
        .await;
    }
    // A new major admission must invalidate the historical grant, even if
    // the status has already returned to Active at the first major fence.
    let outcome = rows
        .update_one(
            doc! {
                "_id": id,
                "status": "active",
                "$and": [predicate, doc! { "$expr": {
                    "$in": [{ "$type": "$op_lease" }, ["missing", "null"]],
                }}],
            },
            mutation,
        )
        .session(session)
        .await?;
    Ok(if outcome.matched_count == 1 {
        TransitionOutcome::Applied
    } else {
        TransitionOutcome::Superseded
    })
}

impl MongoSandboxStore {
    pub(crate) async fn claim_credential_maintenance(
        &self,
        sandbox: &Sandbox,
        grant: &CredentialMaintenanceGrant,
    ) -> Result<bool, SandboxStoreError> {
        let binding = sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        sandbox_mongo::start_transaction(&mut session)
            .await
            .map_err(unavailable)?;
        let row = self
            .sandboxes
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .projection(doc! { "credential_renewal_wake_revision": 1 })
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or(SandboxStoreError::NotFound)?;
        let mut fields = renewal::claim_wake_revision_fields(&row)?;
        fields.insert("credential_maintenance", encoded(grant)?);
        fields.insert("runtime_generation", grant.generation);
        let fence = credential_fence(sandbox, binding, grant)?;
        let outcome = write_active_credential(
            &self.sandboxes,
            &mut session,
            sandbox.id.as_str(),
            fence,
            doc! { "$and": [
                credential_source(sandbox, binding, grant)?,
                doc! { "$expr": { "$and": [
                    { "$gt": [grant.lease_until_ms, { "$toLong": "$$NOW" }] },
                    { "$lte": [grant.lease_until_ms, { "$add": [{ "$toLong": "$$NOW" }, 15_000_i64] }] },
                    renewal_due(),
                    { "$lte": [
                        { "$ifNull": ["$credential_maintenance.lease_until_ms", 0_i64] },
                        { "$toLong": "$$NOW" },
                    ] },
                ]}},
            ]},
            doc! { "$set": fields },
        )
        .await;
        match outcome {
            Ok(TransitionOutcome::Applied) => commit(&mut session).await.map(|()| true),
            Ok(_) => {
                session.abort_guarded().await.map_err(unavailable)?;
                Ok(false)
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                Err(unavailable(error))
            }
        }
    }

    pub(crate) async fn commit_credential_maintenance(
        &self,
        before: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        delivered: &SandboxCredentialAuthority,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        sandbox_mongo::start_transaction(&mut session)
            .await
            .map_err(unavailable)?;
        let result = self
            .publish_credential_maintenance(&mut session, before, grant, delivered, at)
            .await;
        match result {
            Ok(TransitionOutcome::Applied) => commit(&mut session).await.map(|()| true),
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                match result {
                    Ok(_) => Ok(false),
                    Err(ApplyError::Domain(error)) => Err(error),
                    Err(ApplyError::Driver(error)) => Err(unavailable(error)),
                }
            }
        }
    }

    // formal: blocked — Compare the issued fingerprint with the scope before committing pending custody. | async, MongoDB | Decided by consent_targets::key_scope for the services contributing to the fingerprint. | sandbox::worker_tests::native_suspension_tests::service_access::hot_scope_keeps_original_native_request_until_explicit_resume_then_pins_new_request
    pub(crate) async fn stage_managed_credential(
        &self,
        before: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        authority: SandboxCredentialAuthority,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        if !before.credential.source.is_managed()
            || (before.credential.pending.is_some()
                && !retained_pending_requires_replacement(before)?)
            || before.credential.next_generation() != Some(authority.generation)
            || layer2_core::profiles::content_digest(
                &crate::sandbox::credential_key_scope(before).services,
            )
            .map_err(unavailable)?
                != authority.grant_fingerprint
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = before.clone();
        next.credential.key_generation = authority.generation;
        if let Some(displaced) = next.credential.pending.replace(authority) {
            if next
                .credential
                .pending
                .as_ref()
                .is_some_and(|pending| pending.provider_key_id == displaced.provider_key_id)
            {
                return Err(SandboxStoreError::Conflict);
            }
            next.credential
                .queue_revoke(displaced.provider_key_id, at.clone());
        }
        advance_revision(&mut next, at)?;
        self.commit_credential_state(before, &next, grant, None)
            .await
    }

    pub(crate) async fn complete_managed_credential_cleanup(
        &self,
        before: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        provider_key_id: &str,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        let mut next = before.clone();
        next.credential
            .revoke_debt
            .retain(|debt| debt.provider_key_id != provider_key_id);
        if !before.credential.source.is_managed()
            || before.credential.revoke_debt.len() == next.credential.revoke_debt.len()
        {
            return Err(SandboxStoreError::Conflict);
        }
        advance_revision(&mut next, at)?;
        self.commit_credential_state(before, &next, grant, Some(provider_key_id))
            .await
    }

    async fn commit_credential_state(
        &self,
        before: &Sandbox,
        next: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        revoke_key: Option<&str>,
    ) -> Result<bool, SandboxStoreError> {
        let mut session = self.client.start_session().await.map_err(unavailable)?;
        sandbox_mongo::start_transaction(&mut session)
            .await
            .map_err(unavailable)?;
        let result = async {
            let updated = self
                .update_credential_state(&mut session, before, next, grant)
                .await?;
            if updated != TransitionOutcome::Applied {
                return Ok(false);
            }
            if let Some(key) = revoke_key {
                self.delete_credential_material(&mut session, before, key)
                    .await?;
                if next.credential.revoke_debt.is_empty() {
                    self.append_credential_event(&mut session, next).await?;
                }
            }
            Ok(true)
        }
        .await;
        match result {
            Ok(true) => commit(&mut session).await.map(|()| true),
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                result.map_err(store_error)
            }
        }
    }

    async fn publish_credential_maintenance(
        &self,
        session: &mut ClientSession,
        before: &Sandbox,
        grant: &CredentialMaintenanceGrant,
        delivered: &SandboxCredentialAuthority,
        at: String,
    ) -> Result<TransitionOutcome, ApplyError> {
        let Some(next) =
            credential_delivery_projection(before, delivered, at).map_err(ApplyError::Domain)?
        else {
            return Ok(TransitionOutcome::Superseded);
        };
        let outcome = self
            .update_credential_state(session, before, &next, grant)
            .await?;
        if outcome == TransitionOutcome::Applied {
            if let Some(previous) = before
                .credential
                .current
                .as_ref()
                .filter(|_| !before.credential.source.is_managed())
            {
                self.delete_credential_material(session, before, &previous.provider_key_id)
                    .await?;
            }
            if next.credential.revoke_debt.is_empty() {
                self.append_credential_event(session, &next).await?;
            }
        }
        Ok(outcome)
    }

    async fn update_credential_state(
        &self,
        session: &mut ClientSession,
        before: &Sandbox,
        next: &Sandbox,
        grant: &CredentialMaintenanceGrant,
    ) -> Result<TransitionOutcome, ApplyError> {
        let domain = ApplyError::Domain;
        let (fence, predicate) = active_grant_filter(before, grant).map_err(domain)?;
        let revision = signed(next.revision, "credential publication revision")
            .map_err(|error| domain(SandboxStoreError::Corrupt(error)))?;
        let outcome = write_active_credential(
            &self.sandboxes,
            session,
            before.id.as_str(),
            fence,
            predicate,
            doc! {
                "$set": {
                    "revision": revision,
                    "updated_at": &next.updated_at,
                    "record.revision": revision,
                    "record.updated_at": &next.updated_at,
                    "record.credential": encoded(&next.credential).map_err(domain)?,
                },
                "$unset": { "credential_maintenance": "", "credential_renewal": "", "credential_maintenance_wake_revision": "" },
            },
        )
        .await
        .map_err(|error| match error {
            cma_am_mongo_primitives::guarded::GuardedWriteError::Mongo(error) => {
                ApplyError::Driver(error)
            }
            cma_am_mongo_primitives::guarded::GuardedWriteError::Invalid(error) => {
                ApplyError::Domain(SandboxStoreError::Corrupt(error))
            }
        })?;
        if outcome == TransitionOutcome::Applied {
            super::super::sandbox_usage::save::record_saved(self, session, next, before.revision)
                .await?;
        }
        Ok(outcome)
    }

    async fn delete_credential_material(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        provider_key_id: &str,
    ) -> Result<(), ApplyError> {
        let database = self.client.database(&self.sandboxes.namespace().db);
        database
            .collection::<Document>(super::super::sandbox_credentials::SANDBOX_CREDENTIALS)
            .delete_one(doc! {
                "sandbox_id": sandbox.id.as_str(),
                "owner": sandbox.owner.as_str(),
                "provider_key_id": provider_key_id,
            })
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        Ok(())
    }

    async fn append_credential_event(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
    ) -> Result<(), ApplyError> {
        super::super::sandbox_events::append_in_transaction(
            self,
            session,
            &sandbox.id,
            sandbox.updated_at.clone(),
            SandboxEventKind::CredentialChanged {
                key_generation: sandbox.credential.key_generation,
            },
        )
        .await?;
        Ok(())
    }
}

fn advance_revision(sandbox: &mut Sandbox, at: String) -> Result<(), SandboxStoreError> {
    if at < sandbox.updated_at {
        return Err(SandboxStoreError::Conflict);
    }
    sandbox.updated_at = at;
    sandbox.revision = sandbox
        .revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    sandbox
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn store_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

fn credential_source(
    sandbox: &Sandbox,
    binding: &RuntimeBinding,
    grant: &CredentialMaintenanceGrant,
) -> Result<Document, SandboxStoreError> {
    Ok(doc! {
        "owner": sandbox.owner.as_str(),
        "revision": signed(sandbox.revision, "credential source revision")
            .map_err(SandboxStoreError::Corrupt)?,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
        "$expr": { "$and": [
            { "$eq": [{ "$ifNull": ["$runtime_generation", grant.generation] }, grant.generation] },
            { "$eq": ["$owner_epoch", grant.owner_epoch] },
            { "$eq": ["$record.runtime", { "$literal": encoded(binding)? }] },
            { "$eq": ["$record.credential", { "$literal": encoded(&sandbox.credential)? }] },
        ] },
    })
}

fn credential_fence(
    sandbox: &Sandbox,
    binding: &RuntimeBinding,
    grant: &CredentialMaintenanceGrant,
) -> Result<Option<u64>, SandboxStoreError> {
    if sandbox.status != SandboxStatus::Active
        || grant.member.is_empty()
        || grant.owner_epoch <= 0
        || grant.generation <= 0
        || binding.provision_generation != u64::try_from(grant.generation).ok()
        || binding.boot_id.as_deref() != Some(grant.boot_id.as_str())
    {
        return Err(SandboxStoreError::Conflict);
    }
    let fence = sandbox.operation_lease().map(|lease| lease.op_fence);
    if u64::try_from(grant.write_fence).ok()
        != Some(fence.unwrap_or(HISTORICAL_CREDENTIAL_WIRE_FENCE))
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(fence)
}

fn encoded(value: &impl serde::Serialize) -> Result<Document, SandboxStoreError> {
    mongodb::bson::serialize_to_document(value)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

async fn commit(session: &mut ClientSession) -> Result<(), SandboxStoreError> {
    use sandbox_mongo::CommitOutcome;
    match sandbox_mongo::commit_transaction(session).await {
        CommitOutcome::Committed => Ok(()),
        CommitOutcome::Retry(error)
        | CommitOutcome::Failed(error)
        | CommitOutcome::Unknown(error) => Err(unavailable(error)),
    }
}
