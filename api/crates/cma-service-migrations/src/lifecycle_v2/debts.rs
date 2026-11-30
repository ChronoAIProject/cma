use std::collections::BTreeSet;

use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Database,
};
use sha2::{Digest, Sha256};

use super::convergence::{optional_document, required_string};
use crate::{database_error, Result};

pub const OUTBOX_DEBTS: &str = "outbox_debts";
pub const KEY_NAMESPACE: &str = "cma:v2:debt";
pub const SHARD_BUCKET_COUNT: u16 = 1024;
pub const CREDENTIAL_REVOKE: &str = "credential_revoke";
pub const HOME_STORAGE_RELEASE: &str = "home_storage_release";
pub const PENDING: &str = "pending";

pub fn debt_key(resource_id: &str, kind: &str, op_fence: u64) -> String {
    let input = format!("{KEY_NAMESPACE}:{resource_id}:{kind}:{op_fence}");
    format!("{:x}", Sha256::digest(input.as_bytes()))
}

/// IEEE CRC-32 with the same reflected polynomial used by crc32fast.
pub fn sandbox_shard_id(sandbox_id: &str) -> u16 {
    let mut crc = 0xffff_ffff;
    for byte in sandbox_id.as_bytes() {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    (!crc % u32::from(SHARD_BUCKET_COUNT)) as u16
}

const ISSUANCE: &str = "sandbox_credential_issuance";
const CREDENTIALS: &str = "sandbox_credentials";
const REVOCATIONS: &str = "sandbox_credential_revocations";

pub(super) struct Creation<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub fence: i64,
    pub now: DateTime,
    pub shard: &'a Bson,
}

pub(super) async fn enqueue(
    db: &Database,
    session: &mut ClientSession,
    record: &Document,
    creation: &Creation<'_>,
) -> Result<()> {
    if let Some(payload) = credential_payload(db, session, record, creation).await? {
        insert(db, session, creation, CREDENTIAL_REVOKE, payload).await?;
    }

    if let Some(payload) = home_storage_payload(record, creation.id)? {
        insert(db, session, creation, HOME_STORAGE_RELEASE, payload).await?;
    }
    Ok(())
}

pub(super) fn home_storage_payload(
    record: &Document,
    sandbox_id: &str,
) -> Result<Option<Document>> {
    let lifecycle = optional_document(record, "lifecycle")?;
    let home = lifecycle
        .map(|lifecycle| optional_document(lifecycle, "home"))
        .transpose()?
        .flatten();
    if home.is_some_and(|home| home.get_bool("released").ok() == Some(true)) {
        return Ok(None);
    }

    let mut payload = doc! {};
    if let Some(home) = home {
        let request = home
            .get_document("request")
            .map_err(|_| "missing legacy home request")?;
        if required_string(request, "sandbox_id")? != sandbox_id {
            return Err("legacy home belongs to a different sandbox");
        }
        payload.insert("legacy_home", home.clone());
        if let Some(receipt) = optional_document(home, "receipt")? {
            payload.insert("home_pvc", required_string(receipt, "storage_reference")?);
        }
    }
    // Allocation can precede publication of the home record. Preserve the
    // original binding or reservation for the worker to verify before release.
    if let Some(runtime) = optional_document(record, "runtime")? {
        payload.insert("legacy_runtime", runtime.clone());
    }
    if let Some(lifecycle) = lifecycle {
        if let Some(reservation) = optional_document(lifecycle, "runtime_provision")? {
            payload.insert("legacy_runtime_provision", reservation.clone());
        }
    }
    Ok((!payload.is_empty()).then_some(payload))
}

async fn credential_payload(
    db: &Database,
    session: &mut ClientSession,
    record: &Document,
    creation: &Creation<'_>,
) -> Result<Option<Document>> {
    let credential = record
        .get_document("credential")
        .map_err(|_| "missing legacy credential state")?;
    if let Some(source) = optional_document(credential, "source")? {
        match required_string(source, "kind")? {
            "provided" | "binding" => return Ok(None),
            "managed" | "managed_connection" => {}
            _ => return Err("unknown legacy credential source"),
        }
    }

    let intent = db
        .collection::<Document>(ISSUANCE)
        .find_one(doc! {"_id": creation.id})
        .projection(doc! {"record": 1})
        .session(&mut *session)
        .await
        .map_err(database_error)?;
    let mut payload = doc! {};
    if let Some(intent) = intent {
        let intent = intent
            .get_document("record")
            .map_err(|_| "invalid legacy issuance")?;
        if required_string(intent, "sandbox_id")? != creation.id
            || required_string(intent, "owner")? != creation.owner
        {
            return Err("legacy issuance belongs to a different sandbox or owner");
        }
        let identity = intent
            .get_document("identity")
            .map_err(|_| "invalid legacy issuance identity")?;
        match required_string(identity, "kind")? {
            "prepared" => {
                payload.insert("mint_op_id", required_string(intent, "operation_id")?);
                payload.insert(
                    "request_digest",
                    required_string(identity, "request_digest")?,
                );
                payload.insert(
                    "provider_identity",
                    required_string(identity, "provider_identity")?,
                );
            }
            "legacy_unobserved" => {
                payload.insert("legacy_unobserved", true);
            }
            _ => return Err("unknown legacy issuance identity"),
        }
    }

    let mut key_ids = BTreeSet::new();
    for field in ["current", "pending"] {
        if let Some(authority) = optional_document(credential, field)? {
            key_ids.insert(required_string(authority, "provider_key_id")?.to_owned());
        }
    }
    if let Some(debt) = credential.get("revoke_debt") {
        for value in debt.as_array().ok_or("invalid legacy revoke debt")? {
            let value = value.as_document().ok_or("invalid legacy revoke debt")?;
            key_ids.insert(required_string(value, "provider_key_id")?.to_owned());
        }
    }
    // Issuance may commit to custody before the sandbox publishes its key.
    // Keep encrypted values out of the migration and its compensation records.
    for collection in [CREDENTIALS, REVOCATIONS] {
        let mut cursor = db
            .collection::<Document>(collection)
            .find(doc! {"sandbox_id": creation.id})
            .projection(doc! {"_id": 0, "owner": 1, "provider_key_id": 1})
            .session(&mut *session)
            .await
            .map_err(database_error)?;
        while let Some(row) = cursor
            .next(session)
            .await
            .transpose()
            .map_err(database_error)?
        {
            if required_string(&row, "owner")? != creation.owner {
                return Err("legacy credential belongs to a different owner");
            }
            key_ids.insert(required_string(&row, "provider_key_id")?.to_owned());
        }
    }
    if !key_ids.is_empty() {
        payload.insert(
            "legacy_provider_key_ids",
            key_ids.into_iter().collect::<Vec<_>>(),
        );
    }

    // Pre-issuance-ledger workers could dispatch an initial mint before
    // publishing either a provider key ID or a request identity.
    let work = record
        .get_document("work")
        .map_err(|_| "missing legacy work state")?;
    let step = optional_document(work, "step")?
        .map(|step| required_string(step, "kind"))
        .transpose()?;
    if !payload.contains_key("mint_op_id")
        && step == Some("mint_initial_credential")
        && (optional_document(work, "lease")?.is_some()
            || matches!(
                work.get("attempts"),
                Some(Bson::Int32(1..) | Bson::Int64(1..))
            ))
    {
        payload.insert("legacy_unobserved", true);
    }
    Ok((!payload.is_empty()).then_some(payload))
}

pub(super) fn immutable_debt(creation: &Creation<'_>, kind: &str, payload: &Document) -> Document {
    let key = debt_key(creation.id, kind, creation.fence as u64);
    doc! {
        "_id": key, "sandbox_id": creation.id, "owner_id": creation.owner,
        "kind": kind, "op_fence": creation.fence, "payload": payload,
        "shard_id": creation.shard,
    }
}

pub(super) async fn insert(
    db: &Database,
    session: &mut ClientSession,
    creation: &Creation<'_>,
    kind: &str,
    payload: Document,
) -> Result<()> {
    let key = debt_key(creation.id, kind, creation.fence as u64);
    let row = doc! {
        "_id": &key, "debt_key": &key, "sandbox_id": creation.id, "owner_id": creation.owner,
        "kind": kind, "op_fence": creation.fence, "payload": &payload, "status": PENDING,
        "attempts": 0, "next_attempt_at_ms": creation.now.timestamp_millis(),
        "created_at_ms": creation.now.timestamp_millis(), "shard_id": creation.shard,
    };
    // Include immutable authority in the filter. An incompatible existing key
    // fails with a duplicate ID instead of releasing the slot with wrong debt.
    db.collection::<Document>(OUTBOX_DEBTS)
        .update_one(
            immutable_debt(creation, kind, &payload),
            doc! {"$setOnInsert": row},
        )
        .upsert(true)
        .session(session)
        .await
        .map_err(database_error)?;
    Ok(())
}
