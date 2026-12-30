//! The target Sandbox, including all sibling Agents, is the credential boundary.
use super::{SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS};
use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::{Sandbox, SandboxCredentialSource};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub(in crate::store) fn allows_agent_approve_own_sandbox<'a>(
    key: &str,
    hash: Option<&str>,
    held: impl IntoIterator<Item = &'a str>,
    unresolved: bool,
) -> bool {
    !key.trim().is_empty()
        && !unresolved
        && !held.into_iter().any(|id| {
            id == key
                || id
                    .strip_prefix("provided-")
                    .is_some_and(|digest| hash.is_none_or(|value| digest == value))
        })
}

pub(super) fn credential_allows(
    credential: &layer2_core::sandbox::SandboxCredentialState,
    key: &str,
    hash: Option<&str>,
    unresolved: bool,
) -> bool {
    let mut held: Vec<_> = credential
        .current
        .iter()
        .chain(&credential.pending)
        .map(|v| v.provider_key_id.clone())
        .chain(
            credential
                .revoke_debt
                .iter()
                .map(|v| v.provider_key_id.clone()),
        )
        .collect();
    if let SandboxCredentialSource::Provided { key_sha256 } = &credential.source {
        held.push(format!("provided-{key_sha256}"));
    }
    allows_agent_approve_own_sandbox(key, hash, held.iter().map(String::as_str), unresolved)
}

// Turn answers refuse unreadable custody. Service decisions report it as unavailable.
#[derive(PartialEq, Eq)]
pub(in crate::store) enum OriginCheck {
    Allowed,
    Refused,
    InvalidRecord,
}

pub(in crate::store) async fn check_origin(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    key: &str,
    hash: Option<&str>,
    session: &mut ClientSession,
) -> mongodb::error::Result<OriginCheck> {
    let database = store.client.database(&store.sandboxes.namespace().db);
    let target = sandbox.id.as_str();
    let intent = database
        .collection::<Document>(super::issuance::COLLECTION)
        .find_one(doc! {"_id":target})
        .session(&mut *session)
        .await?
        .map(super::decode_issuance_record)
        .transpose();
    let unresolved = match intent {
        Err(_) => return Ok(OriginCheck::InvalidRecord),
        Ok(Some(row)) => {
            row.owner != sandbox.owner
                || row.sandbox_id != sandbox.id
                || row.state == crate::sandbox::IssuanceState::Unknown
        }
        // Inherit the transaction or snapshot session read concern. A
        // majority override cannot be combined with the snapshot timestamp.
        Ok(None) => database
            .collection::<Document>(crate::store::sandbox_mongo::SANDBOXES)
            .find_one(doc! {"_id":target,"credential_issuance_fence":{"$exists":true,"$ne":0}})
            .projection(doc! {"_id":1})
            .session(&mut *session)
            .await?
            .is_some(),
    };
    // Include durably accepted material awaiting publication and detached revocation work.
    if !credential_allows(&sandbox.credential, key, hash, unresolved) {
        return Ok(OriginCheck::Refused);
    }
    let mut ids = vec![key.to_owned()];
    if let Some(hash) = hash {
        ids.push(format!("provided-{hash}"));
    }
    for name in [SANDBOX_CREDENTIALS, SANDBOX_CREDENTIAL_REVOCATIONS] {
        let mut filter = doc! {"sandbox_id":target,"provider_key_id":{"$in":&ids}};
        // A supplied key can be recorded only by digest. Without a digest,
        // its provider ID is unknown, so the comparison cannot prove separation.
        if hash.is_none() {
            filter = doc! {"sandbox_id":target, "$or":[{"provider_key_id":key},
            {"provider_key_id":{"$regex":"^provided-[a-f0-9]{64}$"}}]};
        }
        if let Some(row) = database
            .collection::<Document>(name)
            .find_one(filter)
            .projection(doc! {"provider_key_id":1})
            .session(&mut *session)
            .await?
        {
            return Ok(if row.get_str("provider_key_id").is_ok() {
                OriginCheck::Refused
            } else {
                OriginCheck::InvalidRecord
            });
        }
    }
    Ok(OriginCheck::Allowed)
}

pub(in crate::store) async fn check_snapshot(
    store: &MongoSandboxStore,
    id: &layer2_core::SandboxId,
    key: &str,
    hash: Option<&str>,
) -> Result<bool, layer2_core::sandbox::store::SandboxStoreError> {
    use layer2_core::sandbox::store::SandboxStoreError;
    let unavailable = |_| SandboxStoreError::Unavailable("approval origin unavailable".into());
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(unavailable)?;
    let row = store
        .sandboxes
        .find_one(doc! {"_id":id.as_str()})
        .read_concern(mongodb::options::ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(unavailable)?
        .ok_or(SandboxStoreError::NotFound)?;
    let sandbox = crate::store::sandboxes::read_sandbox(&row)?;
    check_origin(store, &sandbox, key, hash, &mut session)
        .await
        .map(|check| check == OriginCheck::Allowed)
        .map_err(unavailable)
}
