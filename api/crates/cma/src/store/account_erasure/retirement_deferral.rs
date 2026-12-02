//! Discover late managed custody behind the immutable retirement seal.
use super::{guards, Error};
use crate::{
    sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState},
    store::{
        durability::majority_collection,
        outbox_debts::{CredentialTarget, WriterError},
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

pub(in crate::store) const SUPPLEMENT: &str = "retirement_credential_supplement";
const AUTHORITY: &str = "credential_issuance_authority";
pub(in crate::store) const SUPPLEMENT_KEYS: &str = "retirement_credential_supplement_keys";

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
        let Some((identity, authority, target)) = late_key(db, session, sandbox).await? else {
            return Ok(Blocked);
        };
        let seal = Seal::read(row, &sandbox.id, &sandbox.owner, &lease)?;
        let receipt = &seal.receipt;
        let original_fence =
            i64::try_from(receipt.op_fence).map_err(|_| invalid("retirement seal"))?;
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
            return Ok(Blocked);
        }
        if !fence_parent(db, session, row, sandbox, &key).await? {
            return Ok(Blocked);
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
                "status": "pending", "created_at_ms": now, "next_attempt_at_ms": now,
                "attempts": 0_i64,
            });
            debts
                .insert_one(pending)
                .session(session)
                .await
                .map_err(ApplyError::Driver)?;
        }
        return Ok(Deferred);
    }

    let unsettled = majority_collection::<Document>(db, OUTBOX_DEBTS)
        .find_one(doc! {
            "sandbox_id": sandbox.id.as_str(),
            "$or": [{"owner_id": {"$ne": sandbox.owner.as_str()}}, {"status": {"$ne": "settled"}}],
        })
        .projection(doc! {"_id": 1})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if unsettled.is_some() {
        return Ok(Blocked);
    }
    let Some(keys) = row.get(SUPPLEMENT_KEYS) else {
        return Ok(Ready);
    };
    let keys = keys
        .as_array()
        .ok_or_else(|| invalid("supplemental retirement credential keys"))?;
    let settled = majority_collection::<Document>(db, OUTBOX_DEBTS)
        .count_documents(doc! {
            "_id": {"$in": keys},
            "sandbox_id": sandbox.id.as_str(), "owner_id": sandbox.owner.as_str(),
            "op_id": &lease.op_id,
            "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            SUPPLEMENT: {"$type": "object"},
            "status": "settled",
            "settlement.evidence_id": {"$type": "string", "$ne": ""},
        })
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok(if settled == keys.len() as u64 {
        Ready
    } else {
        Blocked
    })
}

async fn fence_parent(
    db: &Database,
    session: &mut ClientSession,
    row: &Document,
    sandbox: &Sandbox,
    key: &str,
) -> Result<bool, ApplyError> {
    let mut filter =
        guards::retired_sandbox_fence(row, sandbox).map_err(|_| invalid("retirement parent"))?;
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

fn supplemental_key(
    sandbox_id: &str,
    owner_id: &str,
    op_id: &str,
    fence: i64,
    identity: &Document,
) -> Result<String, ApplyError> {
    layer2_core::profiles::content_digest(&(
        "retirement-credential-supplement-v1",
        sandbox_id,
        owner_id,
        op_id,
        fence,
        identity,
    ))
    .map_err(|_| invalid("supplemental retirement credential identity"))
}

/// Validate the deterministic envelope before treating it as an ordinary
/// credential effect. The caller also verifies the parent seal while claiming
/// or settling the debt.
pub(in crate::store) fn supplemental_debt_key(
    row: &Document,
) -> Result<Option<String>, WriterError> {
    if !row.contains_key(SUPPLEMENT) {
        return Ok(None);
    }
    let invalid = |_| WriterError::Invalid("supplemental retirement credential identity");
    let identity = row.get_document(SUPPLEMENT).map_err(invalid)?;
    let sandbox = row.get_str("sandbox_id").map_err(invalid)?;
    let owner = row.get_str("owner_id").map_err(invalid)?;
    let op_id = row.get_str("op_id").map_err(invalid)?;
    let fence = row.get_i64("op_fence").map_err(invalid)?;
    let target = CredentialTarget::Key {
        provider_identity: identity
            .get_str("provider_identity")
            .map_err(invalid)?
            .to_owned(),
        provider_key_id: identity
            .get_str("provider_key_id")
            .map_err(invalid)?
            .to_owned(),
    };
    let target_bson = bson::serialize_to_bson(&target)
        .map_err(|_| WriterError::Invalid("supplemental retirement credential target"))?;
    if identity.len() != 3
        || identity.get_i64("generation").map_err(invalid)? <= 0
        || fence <= 0
        || row.get_str("resource_kind").ok() != Some("sandbox")
        || row.get_str("resource_id").ok() != Some(sandbox)
        || row.get_str("kind").ok() != Some(CompensationDebtKind::CredentialRevoke.as_str())
        || row.get("source_guard") != Some(&Bson::Null)
        || row.get_document("payload").ok() != Some(&doc! {"targets": [target_bson]})
    {
        return Err(WriterError::Invalid(
            "supplemental retirement credential identity",
        ));
    }
    let key = supplemental_key(sandbox, owner, op_id, fence, identity)
        .map_err(|_| WriterError::Invalid("supplemental retirement credential identity"))?;
    if row.get_str("_id").ok() != Some(&key) || row.get_str("debt_key").ok() != Some(&key) {
        return Err(WriterError::Invalid(
            "supplemental retirement credential key",
        ));
    }
    Ok(Some(key))
}

async fn late_key(
    db: &Database,
    session: &mut ClientSession,
    sandbox: &Sandbox,
) -> Result<Option<(Document, Document, Document)>, ApplyError> {
    if !sandbox.credential.source.is_managed()
        || sandbox.credential.current.is_some()
        || sandbox.credential.pending.is_some()
        || !sandbox.credential.revoke_debt.is_empty()
    {
        return Ok(None);
    }
    let issuance = majority_collection::<Document>(db, sandbox_credentials::issuance::COLLECTION)
        .find_one(doc! {"_id": sandbox.id.as_str(), "document_schema_version": 1_i64})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let Some(issuance) = issuance.and_then(|row| {
        bson::deserialize_from_bson::<CredentialIssuance>(row.get("record")?.clone()).ok()
    }) else {
        return Ok(None);
    };
    let IssuanceIdentity::Prepared {
        provider_identity,
        request_digest,
    } = &issuance.identity
    else {
        return Ok(None);
    };
    let digest = |value: &str| {
        value.len() == 64
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    if issuance.state != IssuanceState::Accepted
        || issuance.owner != sandbox.owner
        || issuance.sandbox_id != sandbox.id
        || issuance.generation == 0
        || issuance
            .owner_authority
            .is_some_and(|grant| grant.granted_at_ms == 0)
        || !digest(provider_identity)
        || !digest(request_digest)
        || issuance.original_fence == 0
        || issuance.original_holder.is_empty()
        || !(digest(&issuance.operation_id)
            || issuance
                .operation_id
                .strip_prefix("mint_")
                .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok()))
    {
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
        .projection(doc! {"provider_key_id": 1, "source": 1})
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
    let Some(key) = material.get_str("provider_key_id").ok().filter(|key| {
        source.is_managed()
            && cma_am_auth::auth::keys::valid_provider_key_id(key)
            && !key.starts_with("provided-")
    }) else {
        return Ok(None);
    };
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
            bson::serialize_to_bson(&grant).map_err(|_| invalid("retirement credential grant"))?,
        );
    }
    if source == sandbox.credential.source {
        if let Some(connection) = source.initial_connection() {
            captured.insert("connection_ref", &connection.selection.connection_id);
        }
    }
    let authority = doc! {
        "owner_id": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(), "targets": [captured],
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
    Ok(Some((identity, authority, target)))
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
