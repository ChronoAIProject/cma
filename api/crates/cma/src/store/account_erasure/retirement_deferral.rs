//! Discover late managed custody behind the immutable retirement seal.
use super::{guards, Error};
use crate::{
    sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState},
    store::{
        durability::majority_collection,
        outbox_debts::{
            CredentialTarget, WriterError, CREDENTIAL_ISSUANCE_AUTHORITY as AUTHORITY,
            POOL_CLAIM_ADOPTED_EVIDENCE,
        },
        sandbox_credentials::{self, SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS},
        sandbox_mongo::MongoSandboxStore,
        sandbox_transactions::{
            atomic_retire::{retirement_allows_removal, Seal},
            ApplyError,
        },
    },
};
use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox, SandboxCredentialSource, SandboxStatus},
    CompensationDebtKind,
};
use mongodb::{
    bson::{self, doc, Bson, DateTime, Document},
    ClientSession, Database,
};

mod debt;
pub(in crate::store) mod grace;
use debt::supplemental_key;
pub(in crate::store) use debt::{supplemental_debt_key, SUPPLEMENT};
pub(in crate::store) const SUPPLEMENT_KEYS: &str = "retirement_credential_supplement_keys";

mod late_mint;
pub(in crate::store) use late_mint::schedule_late_mint_revocation;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::store) enum Removal {
    Ready,
    Deferred,
    Blocked,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PurgeOutcome {
    Purged,
    Deferred,
}

pub(in crate::store) enum PurgeError {
    Conflict,
    Driver(mongodb::error::Error),
}

pub(in crate::store) async fn qualify(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
) -> Result<Removal, ApplyError> {
    use Removal::{Blocked, Deferred, Ready};

    let Some(lease) = guards::retirement_lease(row).map_err(|_| invalid("retirement lease"))?
    else {
        return Ok(Ready);
    };
    if sandbox.status != SandboxStatus::Retired
        || sandbox.runtime.is_some()
        || sandbox.lifecycle.suspended_runtime.is_some()
        || sandbox.lifecycle.home.iter().any(|home| !home.released)
        || sandbox
            .lifecycle
            .superseded_homes
            .iter()
            .any(|home| !home.home.released)
        || super::sandbox_claims::archive_holds(row)
    {
        return Ok(Blocked);
    }
    let shard = row
        .get_i64("shard_id")
        .or_else(|_| row.get_i32("shard_id").map(i64::from));
    if shard.ok()
        != Some(i64::from(layer2_core::sandbox_shard_id(
            sandbox.id.as_str(),
        )))
    {
        return Ok(Blocked);
    }
    let store = MongoSandboxStore::audit_handles(db.client(), db.name());
    let target = crate::sandbox::native_retire::RetireTarget {
        sandbox_id: &sandbox.id,
        owner: &sandbox.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    if !retirement_allows_removal(&store, session, &target, None).await? {
        return Ok(Blocked);
    }
    if sandbox_credentials::purge::required(db, row, sandbox, session)
        .await
        .map_err(ApplyError::Driver)?
    {
        if !row
            .get_i64("credential_issuance_fence")
            .is_ok_and(|fence| fence > 0)
        {
            return Ok(Blocked);
        }
        let Some(late) = late_key(db, session, sandbox).await? else {
            return Ok(Blocked);
        };
        let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
        return Ok(
            if schedule_supplement(db, session, row, sandbox, &seal, late, 0)
                .await?
                .is_some()
            {
                Deferred
            } else {
                Blocked
            },
        );
    }

    let mut candidates = majority_collection::<Document>(db, OUTBOX_DEBTS)
        .find(doc! {
            "sandbox_id": sandbox.id.as_str(),
            "$or": [{"owner_id": {"$ne": sandbox.owner.as_str()}}, {"status": {"$ne": "settled"}}],
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    while let Some(debt) = candidates
        .next(&mut *session)
        .await
        .transpose()
        .map_err(ApplyError::Driver)?
    {
        // The pool retains its settled prepared-claim receipt for adoption replay.
        if debt.get_str("owner_id").ok() != Some(layer2_core::warm_pool::SYSTEM_WARM_POOL_OWNER_ID)
            || debt.get_str("kind").ok() != Some(CompensationDebtKind::PoolClaimCleanup.as_str())
            || debt
                .get_document("payload")
                .and_then(|p| p.get_bool("is_prepared_refill"))
                .ok()
                != Some(true)
            || debt
                .get_document("settlement")
                .and_then(|s| s.get_str("evidence_id"))
                .ok()
                != Some(POOL_CLAIM_ADOPTED_EVIDENCE)
        {
            return Ok(Blocked);
        }
        match store
            .outbox_debts()
            .reference_settled(session, &debt, None)
            .await
        {
            Ok(true) => {}
            Err(WriterError::Mongo(error)) => return Err(ApplyError::Driver(error)),
            Ok(false) | Err(_) => return Ok(Blocked),
        }
    }
    let Some(keys) = row.get(SUPPLEMENT_KEYS) else {
        return Ok(Ready);
    };
    let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
    Ok(
        if debt::supplements_are_settled(db, session, &seal, keys).await? {
            Ready
        } else {
            Blocked
        },
    )
}

async fn schedule_supplement(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
    seal: &Seal,
    LateKey {
        identity,
        authority,
        target,
    }: LateKey,
    delay_ms: i64,
) -> Result<Option<String>, ApplyError> {
    let receipt = &seal.receipt;
    let original_fence = i64::try_from(receipt.op_fence).map_err(|_| invalid("retirement seal"))?;
    let kind = CompensationDebtKind::CredentialRevoke.as_str();
    let key = supplemental_key(
        sandbox.id.as_str(),
        sandbox.owner.as_str(),
        &receipt.op_id,
        original_fence,
        &identity,
    )?;
    let envelope = doc! {
        "_id": &key, "debt_key": &key, "kind": kind,
        "resource_kind": "sandbox", "resource_id": sandbox.id.as_str(),
        "sandbox_id": sandbox.id.as_str(), "owner_id": sandbox.owner.as_str(),
        "op_id": &receipt.op_id, "op_fence": original_fence,
        "shard_id": i32::from(layer2_core::sandbox_shard_id(sandbox.id.as_str())),
        "source_guard": Bson::Null,
        "payload": {"targets": [&target]},
        AUTHORITY: authority,
        SUPPLEMENT: identity,
    };
    let debts = majority_collection::<Document>(db, OUTBOX_DEBTS);
    if debts
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(), "owner_id": sandbox.owner.as_str(),
            SUPPLEMENT: {"$exists": false}, "kind": kind,
            "payload.targets": {"$elemMatch": &target},
        })
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Ok(None);
    }
    if !fence_parent(db, session, row, sandbox, &key).await? {
        return Ok(None);
    }
    if supplemental_debt_key(&envelope).ok().flatten().as_deref() != Some(key.as_str()) {
        return Err(invalid("supplemental retirement credential key"));
    }
    if let Some(prior) = debts
        .find_one(doc! {"_id": &key})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    {
        if envelope
            .iter()
            .any(|(field, value)| prior.get(field) != Some(value))
        {
            return Err(invalid("supplemental retirement credential debt"));
        }
    } else {
        let now = DateTime::now().timestamp_millis();
        let mut pending = envelope;
        pending.extend(doc! {
            "status": "pending", "created_at_ms": now,
            "next_attempt_at_ms": now.saturating_add(delay_ms),
            "attempts": 0_i64,
        });
        debts
            .insert_one(pending)
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
    }
    Ok(Some(key))
}

async fn fence_parent(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
    key: &str,
) -> Result<bool, ApplyError> {
    let mut filter =
        guards::retirement_sandbox_fence(row, sandbox).map_err(|_| invalid("retirement parent"))?;
    for field in [
        "retirement_seal",
        "retirement_expected_debt_groups",
        "purge_after",
        super::sandbox_claims::FIELD,
        "credential_issuance_fence",
    ] {
        filter.insert(
            field,
            match row.get(field) {
                Some(value) => doc! {"$eq": value},
                None => doc! {"$exists": false},
            },
        );
    }
    let changed = majority_collection::<Document>(db, "sandboxes")
        .update_one(filter, doc! {"$addToSet": {SUPPLEMENT_KEYS: key}})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(changed.matched_count == 1)
}

struct LateKey {
    identity: Document,
    authority: Document,
    target: Document,
}

async fn late_key(
    db: &Database,
    session: &mut ClientSession,
    sandbox: &Sandbox,
) -> Result<Option<LateKey>, ApplyError> {
    if !sandbox.credential.source.is_managed()
        || sandbox.credential.current.is_some()
        || sandbox.credential.pending.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
    {
        return Ok(None);
    }
    let issuance = majority_collection::<Document>(db, sandbox_credentials::issuance::COLLECTION)
        .find_one(doc! {"_id": sandbox.id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let Some(issuance) =
        issuance.and_then(|row| sandbox_credentials::decode_issuance_record(row).ok())
    else {
        return Ok(None);
    };
    if issuance.state != IssuanceState::Accepted || issuance.owner != sandbox.owner {
        return Ok(None);
    }
    let generation = i64::try_from(issuance.generation)
        .map_err(|_| invalid("retirement credential generation"))?;
    let Some(material) = majority_collection::<Document>(db, SANDBOX_CREDENTIALS)
        .find_one(doc! {
            "_id": format!("{}:{generation:020}", sandbox.id),
            "sandbox_id": sandbox.id.as_str(), "owner": sandbox.owner.as_str(),
            "generation": generation,
        })
        .projection(doc! {"provider_key_id": 1, "source": 1, "github_route": 1})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(None);
    };
    let source = match material.get("source") {
        None => SandboxCredentialSource::Managed,
        Some(source) => match bson::deserialize_from_bson(source.clone()) {
            Ok(value) => value,
            Err(_) => return Ok(None),
        },
    };
    let Some(key) = material
        .get_str("provider_key_id")
        .ok()
        .filter(|_| source.is_managed())
    else {
        return Ok(None);
    };
    let Some(late) = LateKey::new(sandbox, &issuance, key, material.get("github_route"), None)?
    else {
        return Ok(None);
    };
    // Old revocation rows omit the material generation. A foreign owner with
    // the same key cannot supply or inherit the new obligation's authority.
    if majority_collection::<Document>(db, SANDBOX_CREDENTIAL_REVOCATIONS)
        .find_one(
            doc! {"sandbox_id": sandbox.id.as_str(), "provider_key_id": key,
            "owner": {"$ne": sandbox.owner.as_str()}},
        )
        .projection(doc! {"_id": 1})
        .session(session)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Ok(None);
    }
    Ok(Some(late))
}

impl LateKey {
    fn new(
        sandbox: &Sandbox,
        issuance: &CredentialIssuance,
        key: &str,
        route: Option<&Bson>,
        captured_connection: Option<&str>,
    ) -> Result<Option<Self>, ApplyError> {
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = &issuance.identity
        else {
            return Ok(None);
        };
        if !cma_am_auth::auth::keys::valid_provider_key_id(key) || key.starts_with("provided-") {
            return Ok(None);
        }
        let generation = i64::try_from(issuance.generation)
            .map_err(|_| invalid("retirement credential generation"))?;
        let identity = doc! {
            "provider_identity": provider_identity, "provider_key_id": key, "generation": generation,
        };
        let target = bson::serialize_to_document(&CredentialTarget::Key {
            provider_identity: provider_identity.clone(),
            provider_key_id: key.to_owned(),
        })
        .map_err(|_| invalid("retirement credential target"))?;
        let mut captured = doc! {
            "target": &target,
            "issuance": {"mint_op_id": &issuance.operation_id, "request_digest": request_digest, "generation": generation},
        };
        if let Some(grant) = issuance.owner_authority {
            captured.insert(
                "original_grant",
                bson::serialize_to_bson(&grant)
                    .map_err(|_| invalid("retirement credential grant"))?,
            );
        }
        let mut connection = captured_connection
            .map(str::to_owned)
            .or_else(|| crate::sandbox::issuance_connection_ref(sandbox, issuance));
        if let Some(route) = route.filter(|route| **route != Bson::Null) {
            let route =
                bson::deserialize_from_bson::<layer3_adapter::GithubCredentialRoute>(route.clone())
                    .map_err(|_| invalid("retirement credential route"))?;
            if !route.is_valid()
                || connection
                    .as_ref()
                    .is_some_and(|pinned| pinned != &route.service_id)
            {
                return Ok(None);
            }
            connection = Some(route.service_id);
        }
        if let Some(connection) = connection {
            captured.insert("connection_ref", connection);
        }
        let authority = doc! {
            "owner_id": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(), "targets": [captured],
        };
        Ok(Some(Self {
            identity,
            authority,
            target,
        }))
    }
}

pub(in crate::store) async fn qualify_purge(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
) -> Result<Removal, ApplyError> {
    if row.contains_key("retirement_seal") {
        return qualify(db, session, row, sandbox).await;
    }
    if sandbox_credentials::purge::required(db, row, sandbox, session)
        .await
        .map_err(ApplyError::Driver)?
    {
        return Ok(Removal::Blocked);
    }
    qualify(db, session, row, sandbox).await
}

pub(super) fn erasure_error(error: ApplyError) -> Error {
    match error {
        ApplyError::Driver(error) => error.into(),
        ApplyError::Domain(SandboxStoreError::InvalidTransaction(field)) => {
            Error::InvalidRecord(field)
        }
        ApplyError::Domain(error) => Error::Store(error.to_string()),
    }
}

pub(in crate::store) fn purge_due(sandbox: &Sandbox, now: &str) -> bool {
    sandbox
        .purge_after
        .as_deref()
        .and_then(|deadline| DateTime::parse_rfc3339_str(deadline).ok())
        .zip(DateTime::parse_rfc3339_str(now).ok())
        .is_some_and(|(deadline, now)| deadline <= now)
}

fn invalid(field: &'static str) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::InvalidTransaction(field))
}

#[cfg(test)]
#[path = "retirement_deferral_tests.rs"]
mod tests;
